import { Button } from "@heroui/react";
import { useState } from "react";

import { useQuery } from "./api";
import type { WebSettings as SavedWebSettings } from "./generated";
import { useI18n } from "./preferences";
import { RustDialog } from "./rust-dialog";
import { Failure } from "./ui";

const names: Record<string, string> = {
  parallel: "Parallel · EU",
  tinfoil: "Tinfoil · TEE",
};

export function WebSettings() {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const { data, error } = useQuery<{
    webSettings: Pick<SavedWebSettings, "provider">;
  }>("query{webSettings{provider}}");
  const settings = data?.webSettings;

  return (
    <section className="space-y-3" aria-labelledby="web-settings-title">
      <h2 id="web-settings-title" className="text-base font-medium">
        {t("Websuche und Seitenabruf")}
      </h2>
      <p className="text-sm leading-6 text-muted">
        {t(
          "Gilt für Kurzchats und Projektagenten ab der nächsten Nachricht. Ein fest gewählter Dienst ersetzt die Websuche des Modells. Bei Fehlern findet kein Anbieterwechsel statt.",
        )}
      </p>
      <Failure message={error} />
      <div className="flex flex-wrap items-center gap-3">
        <Button
          variant="secondary"
          isDisabled={!settings}
          onPress={() => setOpen(true)}
        >
          {t("Websuche konfigurieren")}
        </Button>
        {settings && (
          <span className="text-sm text-muted">
            {t(names[settings.provider] ?? "Automatisch")}
          </span>
        )}
      </div>
      {open && <RustDialog mode="web" onClose={() => setOpen(false)} />}
    </section>
  );
}
