import { Button } from "@heroui/react";
import { lazy, Suspense } from "react";

import { useAPI } from "./api";
import { useI18n } from "./preferences";

// Keep the WASM emulator and its renderer out of the normal conversation path.
const VMTerminal = lazy(() =>
  import("./vm-terminal").catch(() => ({ default: TerminalLoadError })),
);

function TerminalLoadError({ onClose }: { onClose: () => void }) {
  const api = useAPI();
  const { t } = useI18n();
  return (
    <div role="alert" className="flex flex-wrap items-center gap-2">
      <span>{t("Terminal konnte nicht geladen werden.")}</span>
      <Button size="sm" onPress={() => void api.reloadWhenReachable()}>
        {t("Seite neu laden")}
      </Button>
      <Button size="sm" variant="ghost" onPress={onClose}>
        {t("Schließen")}
      </Button>
    </div>
  );
}

export function TerminalDialog({
  projectId,
  projectName,
  agentId = "",
  hasRepository,
  onClose,
}: {
  projectId: string;
  projectName: string;
  agentId?: string;
  hasRepository: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  return (
    <Suspense
      fallback={<span role="status">{t("Terminal wird geladen …")}</span>}
    >
      <VMTerminal
        key={`${projectId}:${agentId}`}
        projectId={projectId}
        projectName={projectName}
        agentId={agentId}
        hasRepository={hasRepository}
        onClose={onClose}
      />
    </Suspense>
  );
}
