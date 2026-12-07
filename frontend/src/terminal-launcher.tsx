import { Button } from "@heroui/react";
import { lazy, Suspense, useRef, useState } from "react";

import { Icon } from "./icons";
import { useI18n } from "./preferences";

// Keep the WASM emulator and its renderer out of the normal conversation path.
const VMTerminal = lazy(() =>
  import("./vm-terminal").catch(() => ({ default: TerminalLoadError })),
);

function TerminalLoadError({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  return (
    <div role="alert" className="flex flex-wrap items-center gap-2">
      <span>{t("Terminal konnte nicht geladen werden.")}</span>
      <Button size="sm" onPress={() => location.reload()}>
        {t("Seite neu laden")}
      </Button>
      <Button size="sm" variant="ghost" onPress={onClose}>
        {t("Schließen")}
      </Button>
    </div>
  );
}

export function TerminalLauncher({
  projectId,
  projectName,
  agentId = "",
  hasRepository,
}: {
  projectId: string;
  projectName: string;
  agentId?: string;
  hasRepository: boolean;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const close = () => {
    setOpen(false);
    requestAnimationFrame(() => trigger.current?.focus());
  };
  return (
    <>
      <Button
        ref={trigger}
        data-task-terminal
        isIconOnly
        variant="ghost"
        className="min-h-11 min-w-11"
        aria-label={t("Terminal in der VM öffnen")}
        onPress={() => setOpen(true)}
      >
        <Icon name="terminal" className="size-5" />
      </Button>
      {open && (
        <Suspense
          fallback={<span role="status">{t("Terminal wird geladen …")}</span>}
        >
          <VMTerminal
            key={`${projectId}:${agentId}`}
            projectId={projectId}
            projectName={projectName}
            agentId={agentId}
            hasRepository={hasRepository}
            onClose={close}
          />
        </Suspense>
      )}
    </>
  );
}
