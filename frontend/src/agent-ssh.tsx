import { Button } from "@heroui/react";
import { useEffect, useId, useState } from "react";

import { type API, useAPI } from "./api";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { Failure, Inspect, Loading, useAction } from "./ui";

type SSHAccess = {
  publicKey: string;
  compatiblePublicKey?: string;
  canEdit: boolean;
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
  const url = `/agent-ssh/${encodeURIComponent(agentId)}`;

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

  async function createCompatibleKey() {
    setAccess(
      await loadSSHAccess(api, url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: "compatible" }),
      }),
    );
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
              onPress={() => action.run(createCompatibleKey)}
            >
              {t("Kompatibilitätsschlüssel erstellen")}
            </Button>
          ) : null}
          <Failure message={action.error} />
        </div>
      )}
    </Inspect>
  );
}
