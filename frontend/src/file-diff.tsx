import { Accordion } from "@heroui/react";
import { useEffect, useRef } from "react";

import type { FileChange } from "./generated";
import { DiffStats } from "./diff-presentation";
import { useI18n } from "./preferences";
import { useProjectPath } from "./project-path";
import { loadRust } from "./rust";

const kinds: Record<string, string> = {
  created: "Erstellt",
  modified: "Geändert",
  deleted: "Gelöscht",
  unchanged: "Unverändert",
};

function FileDiffContent({ change }: { change: FileChange }) {
  const { t } = useI18n();
  const target = useRef<HTMLDivElement>(null);
  const data = JSON.stringify(change);
  useEffect(() => {
    const host = target.current;
    if (!host) return;
    let active = true;
    void loadRust()
      .then((rust) => {
        if (active) rust.render_diff(host, data);
      })
      .catch(() => {
        if (active)
          host.textContent =
            change.patch || change.notice || t("Kein Text-Diff verfügbar.");
      });
    return () => {
      active = false;
      host.replaceChildren();
    };
  }, [data, t]);
  return <div ref={target} />;
}

export function FileDiff({ change }: { change: FileChange }) {
  const { t } = useI18n();
  const projectPath = useProjectPath();
  return (
    <Accordion
      hideSeparator
      defaultExpandedKeys={["diff"]}
      className="my-2 min-w-0 rounded-lg border border-border bg-background"
    >
      <Accordion.Item id="diff">
        <Accordion.Heading>
          <Accordion.Trigger className="min-h-11 min-w-0 gap-3 px-3 py-2 font-mono text-xs">
            <span
              title={change.path}
              className="min-w-0 flex-1 break-all text-left font-medium"
            >
              {projectPath(change.path)}
            </span>
            <span className="sr-only">
              {t(kinds[change.kind] ?? "Geändert")}
            </span>
            <DiffStats added={change.added} removed={change.removed} />
            <Accordion.Indicator className="shrink-0 text-muted" />
          </Accordion.Trigger>
        </Accordion.Heading>
        <Accordion.Panel>
          <Accordion.Body className="min-w-0 border-t border-border p-0">
            <FileDiffContent change={change} />
          </Accordion.Body>
        </Accordion.Panel>
      </Accordion.Item>
    </Accordion>
  );
}
