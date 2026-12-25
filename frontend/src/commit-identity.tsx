import { Button } from "@heroui/react";
import { useState } from "react";
import { useAPI, useQuery } from "./api";
import type { CommitIdentity } from "./generated";
import { useI18n } from "./preferences";
import { Failure, Loading } from "./ui";
import { RustDialog } from "./rust-dialog";

export function CommitIdentitySettings() {
  const { t } = useI18n();
  const api = useAPI();
  const { data, error, loading } = useQuery<{ commitIdentity: CommitIdentity }>(
    "{commitIdentity{name email}}",
  );
  const [editing, setEditing] = useState(false);
  const saved = data?.commitIdentity;
  return (
    <section
      aria-labelledby="commit-identity-title"
      className="border-t border-border pt-8"
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 id="commit-identity-title" className="text-base font-medium">
            {t("Standard-Identität für Commits")}
          </h2>
          <Button
            variant="secondary"
            className="min-h-11"
            isDisabled={!data}
            onPress={() => setEditing(true)}
          >
            {t("Bearbeiten")}
          </Button>
        </div>
        {loading && !data ? (
          <Loading />
        ) : (
          <div className="min-w-0 text-sm">
            <p className="break-words">
              {saved?.name || t("Noch nicht festgelegt")}
            </p>
            {saved?.email && (
              <p className="break-all text-muted">{saved.email}</p>
            )}
          </div>
        )}
        <Failure message={error} onRetry={() => api.refresh()} />
      </div>
      {editing && (
        <RustDialog
          mode="identity"
          value={saved ?? { name: "", email: "" }}
          onClose={() => setEditing(false)}
        />
      )}
    </section>
  );
}
