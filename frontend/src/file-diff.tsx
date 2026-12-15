import { Accordion } from "@heroui/react";
import { MoreButton } from "./batches";
import { useMemo, useState } from "react";

import type { FileChange } from "./generated";
import { DiffStats, diffTone } from "./diff-presentation";
import { useI18n } from "./preferences";
import { useProjectPath } from "./project-path";
import { DiffSyntax, SyntaxTokens, type SyntaxToken } from "./syntax";

export type DiffLine = {
  kind: "context" | "added" | "removed" | "hunk" | "note";
  text: string;
  oldLine?: number;
  newLine?: number;
};

// Hunk coordinates, rather than array indexes, determine the two line numbers.
// File headers are metadata; a code line starting with +++ is still an addition.
function patchLines(patch: string): DiffLine[] {
  let oldLine = 0;
  let newLine = 0;
  let inHunk = false;
  const lines = patch.split("\n");
  if (lines.at(-1) === "") lines.pop();

  return lines.flatMap((line): DiffLine[] => {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunk) {
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      inHunk = true;

      return [{ kind: "hunk", text: line }];
    }

    if (!inHunk) {
      return [];
    }

    if (line.startsWith("+")) {
      return [{ kind: "added", text: line.slice(1), newLine: newLine++ }];
    }

    if (line.startsWith("-")) {
      return [{ kind: "removed", text: line.slice(1), oldLine: oldLine++ }];
    }

    if (line.startsWith(" ")) {
      return [
        {
          kind: "context",
          text: line.slice(1),
          oldLine: oldLine++,
          newLine: newLine++,
        },
      ];
    }

    return [{ kind: "note", text: line }];
  });
}

const notices: Record<string, string> = {
  binary: "Für Binärdateien ist kein Text-Diff verfügbar.",
  too_large: "Die Datei ist für einen Text-Diff zu groß.",
  unavailable: "Der vorherige Dateiinhalt konnte nicht gelesen werden.",
  worktree_truncated: "Der Git-Diff wird gekürzt angezeigt.",
  directory:
    "Verzeichnis entfernt. Für Verzeichnisse ist kein Text-Diff verfügbar.",
};

const kinds: Record<string, string> = {
  created: "Erstellt",
  modified: "Geändert",
  deleted: "Gelöscht",
  unchanged: "Unverändert",
};

export function FileDiffContent({
  change,
  onLine,
  activeLine,
}: {
  change: FileChange;
  onLine?: (line: DiffLine) => void;
  activeLine?: DiffLine;
}) {
  const { t } = useI18n();
  const [visibleLines, setVisibleLines] = useState(80);
  const lines = useMemo(() => patchLines(change.patch), [change.patch]);
  const metadataOnly = !lines.length && Boolean(change.patch.trim());
  const renderRows = (highlighted?: SyntaxToken[][]) =>
    lines.slice(0, visibleLines).map((line, index) => (
      <tr
        key={index}
        className={`${diffTone[line.kind]} ${activeLine && line.oldLine === activeLine.oldLine && line.newLine === activeLine.newLine ? "outline-1 -outline-offset-1 outline-accent" : ""}`}
      >
        <td className="w-10 min-w-10 select-none px-2 text-right">
          {onLine &&
          line.oldLine !== undefined &&
          line.newLine === undefined ? (
            <button
              type="button"
              className="rounded px-0.5 underline decoration-current/40 underline-offset-2 hover:bg-danger/15 focus-visible:outline-2 focus-visible:outline-focus"
              onClick={() => onLine(line)}
              aria-label={t("Alte Zeile") + " " + line.oldLine}
            >
              {line.oldLine}
            </button>
          ) : (
            line.oldLine
          )}
        </td>
        <td className="w-10 min-w-10 select-none px-2 text-right">
          {onLine && line.newLine !== undefined ? (
            <button
              type="button"
              className="rounded px-0.5 underline decoration-current/40 underline-offset-2 hover:bg-accent/15 focus-visible:outline-2 focus-visible:outline-focus"
              onClick={() => onLine(line)}
              aria-label={t("Neue Zeile") + " " + line.newLine}
            >
              {line.newLine}
            </button>
          ) : (
            line.newLine
          )}
        </td>
        <td className="w-5 min-w-5 select-none text-center">
          {line.kind === "added" ? "+" : line.kind === "removed" ? "−" : ""}
        </td>
        <td className="whitespace-pre pr-4">
          {line.kind === "note" &&
          line.text === "\\ No newline at end of file" ? (
            t("Kein Zeilenumbruch am Dateiende")
          ) : (
            <code
              className={
                ["context", "added", "removed"].includes(line.kind)
                  ? "syntax-highlight"
                  : undefined
              }
            >
              {highlighted?.[index] ? (
                <SyntaxTokens tokens={highlighted[index]} />
              ) : (
                line.text || " "
              )}
            </code>
          )}
        </td>
      </tr>
    ));

  return (
    <>
      {lines.length > 0 && (
        <div
          role="region"
          aria-label={t("Dateiänderungen: {path}", { path: change.path })}
          tabIndex={0}
          className="min-w-0 overflow-x-auto outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-focus"
        >
          <table className="w-max min-w-full border-collapse font-mono text-xs leading-6">
            <caption className="sr-only">
              {t("Dateiänderungen: {path}", { path: change.path })}
            </caption>
            <thead className="sr-only">
              <tr>
                <th>{t("Alte Zeile")}</th>
                <th>{t("Neue Zeile")}</th>
                <th>{t("Änderung")}</th>
                <th>{t("Inhalt")}</th>
              </tr>
            </thead>
            <tbody>
              <DiffSyntax lines={lines} language={change.path}>
                {renderRows}
              </DiffSyntax>
            </tbody>
          </table>
        </div>
      )}
      {metadataOnly && (
        <pre className="overflow-x-auto px-3 py-2 font-mono text-xs leading-6">
          {change.patch}
        </pre>
      )}
      <MoreButton
        batch={{
          hasMore: visibleLines < lines.length,
          showMore: () => setVisibleLines((count) => count + 80),
        }}
      />
      {(change.notice ||
        change.truncated ||
        (!lines.length && !metadataOnly)) && (
        <p className="px-3 py-2 text-xs leading-6 text-muted" role="note">
          {change.notice
            ? t(notices[change.notice] ?? "Kein Text-Diff verfügbar.")
            : change.truncated
              ? t(
                  "Diff gekürzt. Die Zeilenzähler gelten für die gesamte Änderung.",
                )
              : t(
                  change.kind === "unchanged"
                    ? "Dateiinhalt unverändert."
                    : "Leere Datei.",
                )}
        </p>
      )}
    </>
  );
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
