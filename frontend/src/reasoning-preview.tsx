import { useEffect, useMemo, useState, useSyncExternalStore } from "react";

import { useAPI } from "./api";
import type { LiveResponse } from "./live-responses";
import { useI18n } from "./preferences";

export function ReasoningPreview({
  agentId,
  active,
}: {
  agentId: string;
  active: boolean;
}) {
  const { reasoning } = useAPI();
  const { t } = useI18n();
  const source = useMemo(
    () => ({
      subscribe: (listener: () => void) =>
        reasoning.subscribe(agentId, listener),
      snapshot: () => reasoning.get(agentId),
    }),
    [reasoning, agentId],
  );
  const frame = useSyncExternalStore(source.subscribe, source.snapshot);
  const current = active && frame?.text.trim() ? frame : undefined;
  const [leaving, setLeaving] = useState<LiveResponse>();

  useEffect(() => {
    if (current) {
      setLeaving(current);
      return;
    }
    const timer = setTimeout(() => setLeaving(undefined), 180);
    return () => clearTimeout(timer);
  }, [current]);

  const preview = current ?? leaving;
  if (!preview) return null;

  const summary = preview.reasoning === "summary";
  const label = t(summary ? "Zusammenfassung" : "Denkt nach …");
  return (
    <aside
      aria-label={label}
      aria-live="off"
      aria-hidden={!current}
      data-fading={!current}
      className="reasoning-preview my-1 min-w-0 overflow-hidden rounded-lg bg-default/40 px-3 py-2 text-sm text-muted"
    >
      {summary && (
        <div className="mb-0.5 text-xs font-medium text-foreground">
          {label}
        </div>
      )}
      <div className="flex max-h-[4.5em] flex-col justify-end overflow-hidden leading-[1.5] [overflow-wrap:anywhere]">
        <p>{preview.text}</p>
      </div>
    </aside>
  );
}
