import { useEffect, useMemo, useState } from "react";
import { Button } from "@heroui/react";
import { type API, useAPI } from "./api";
import { FileDiff, type DiffLine } from "./file-diff";
import type { FileChange, Message } from "./generated";
import { useI18n } from "./preferences";
import { Failure, Loading } from "./ui";

type Comment = { change: FileChange; line: DiffLine; text: string };
type WorkspaceChanges = {
  files: { path: string; status: string }[];
  truncated: boolean;
  diff: FileChange | null;
};

async function loadChanges(
  api: API,
  agentId: string,
  signal: AbortSignal,
  path = "",
): Promise<WorkspaceChanges> {
  const response = await api.fetch(
    `/workspace-changes/${encodeURIComponent(agentId)}?${new URLSearchParams({ path })}`,
    { signal },
  );
  if (!response.ok) {
    const body = await response.json().catch(() => undefined);
    throw new Error(
      body?.message || "Der Arbeitsbaum konnte nicht gelesen werden.",
    );
  }
  return response.json();
}

function reviewFiles(messages: Message[]) {
  const files = new Map<string, FileChange>();
  for (const message of messages) {
    for (const change of message.changes?.length
      ? message.changes
      : message.change
        ? [message.change]
        : []) {
      files.set(change.path, change);
    }
  }
  return files;
}

function sameRevision(a: FileChange, b?: FileChange) {
  return a.id === b?.id && a.patch === b.patch;
}

function location(line: DiffLine) {
  return line.newLine === undefined
    ? `old:${line.oldLine}`
    : `new:${line.newLine}`;
}

export function ChangeReview({
  messages,
  workspaceAgentId,
  onSend,
}: {
  messages: Message[];
  workspaceAgentId?: string;
  onSend?: (text: string) => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const [history, setHistory] = useState(!workspaceAgentId);
  const [revision, setRevision] = useState(0);
  const [workspace, setWorkspace] = useState<WorkspaceChanges>();
  const [workspaceError, setWorkspaceError] = useState("");
  const [diffs, setDiffs] = useState(new Map<string, FileChange>());
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffError, setDiffError] = useState("");
  const historical = useMemo(() => reviewFiles(messages), [messages]);
  const [path, setPath] = useState("");
  const [draft, setDraft] = useState<Comment>();
  const [comments, setComments] = useState<Comment[]>([]);
  const selected = history
    ? (historical.get(path) ?? historical.values().next().value)
    : diffs.get(path);
  const stale = (comment: Comment) =>
    !sameRevision(
      comment.change,
      (comment.change.id.startsWith("worktree-") ? diffs : historical).get(
        comment.change.path,
      ),
    );

  useEffect(() => {
    if (!workspaceAgentId || history) return;
    const request = new AbortController();
    setWorkspace(undefined);
    setWorkspaceError("");
    void loadChanges(api, workspaceAgentId, request.signal)
      .then((changes) => {
        if (!request.signal.aborted) setWorkspace(changes);
      })
      .catch((error: Error) => {
        if (!request.signal.aborted) setWorkspaceError(error.message);
      });
    return () => request.abort();
  }, [api, history, revision, workspaceAgentId]);

  useEffect(() => {
    if (!workspaceAgentId || history || !path) return;
    const request = new AbortController();
    setDiffLoading(true);
    setDiffError("");
    void loadChanges(api, workspaceAgentId, request.signal, path)
      .then(({ diff }) => {
        if (request.signal.aborted) return;
        setDiffs((previous) => {
          const next = new Map(previous);
          if (diff) next.set(path, diff);
          else next.delete(path);
          return next;
        });
      })
      .catch((error: Error) => {
        if (!request.signal.aborted) setDiffError(error.message);
      })
      .finally(() => {
        if (!request.signal.aborted) setDiffLoading(false);
      });
    return () => request.abort();
  }, [api, history, path, revision, workspaceAgentId]);

  const refresh = () => {
    setDiffs(new Map());
    setRevision((value) => value + 1);
  };

  const send = () => {
    if (!onSend || !comments.length || comments.some(stale) || draft) return;
    onSend(
      `Review feedback (line numbers refer to the reviewed diff snapshots, not the current workspace):\n${comments.map(({ change, line, text }) => `\n${JSON.stringify(change.path)} ${location(line)} · diff ${change.id}\nReviewed line: ${JSON.stringify(line.text)}\n${text}`).join("\n")}`,
    );
    setComments([]);
  };

  return (
    <section className="space-y-3" aria-label={t("Änderungen")}>
      {workspaceAgentId && (
        <div className="flex flex-wrap gap-2">
          <Button
            variant="secondary"
            onPress={() => {
              setPath("");
              setHistory(!history);
            }}
          >
            {t(history ? "Arbeitsbaum anzeigen" : "Aufgezeichnete Diffs")}
          </Button>
          {!history && (
            <Button variant="ghost" onPress={refresh}>
              {t("Aktualisieren")}
            </Button>
          )}
        </div>
      )}
      {history ? (
        selected ? (
          <label className="block text-sm">
            {t("Datei")}
            <select
              className="ml-2 max-w-full rounded border border-border bg-background p-2"
              value={selected.path}
              onChange={(event) => setPath(event.target.value)}
            >
              {[...historical.keys()].sort().map((file) => (
                <option key={file}>{file}</option>
              ))}
            </select>
          </label>
        ) : (
          <p>{t("Keine aufgezeichneten Dateiänderungen.")}</p>
        )
      ) : (
        <>
          <Failure message={workspaceError} onRetry={refresh} />
          {!workspace && !workspaceError && <Loading />}
          {workspace && (
            <>
              {workspace.files.length ? (
                <ul className="max-h-56 space-y-0.5 overflow-auto">
                  {workspace.files.map(({ path: file, status }) => (
                    <li key={file}>
                      <button
                        type="button"
                        aria-pressed={file === path}
                        className="flex min-h-11 w-full items-center gap-3 rounded px-2 text-left text-sm hover:bg-surface-secondary aria-pressed:bg-surface-secondary"
                        onClick={() => setPath(file)}
                      >
                        <span className="shrink-0 text-muted">
                          {t(
                            status === "??" || status.includes("A")
                              ? "Neu"
                              : status.includes("D")
                                ? "Gelöscht"
                                : "Geändert",
                          )}
                        </span>
                        <span className="min-w-0 break-all font-mono">
                          {file}
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              ) : (
                <p>{t("Keine Änderungen im Arbeitsbaum.")}</p>
              )}
              {workspace.truncated && (
                <p role="status">{t("Die Änderungsliste wurde gekürzt.")}</p>
              )}
            </>
          )}
          {path && diffLoading && <Loading />}
          {path && <Failure message={diffError} onRetry={refresh} />}
          {path && workspace && !selected && !diffError && !diffLoading && (
            <p>{t("Für diese Datei ist kein aktueller Diff verfügbar.")}</p>
          )}
        </>
      )}
      {selected && (history || (!diffLoading && !diffError)) && (
        <FileDiff
          key={selected.path + selected.id}
          change={selected}
          onLine={
            onSend
              ? (line) => setDraft({ change: selected, line, text: "" })
              : undefined
          }
        />
      )}
      {draft && onSend && (
        <form
          className="space-y-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (draft.text.trim() && !stale(draft)) {
              setComments([...comments, draft]);
              setDraft(undefined);
            }
          }}
        >
          <label className="block text-sm">
            {draft.change.path} · {location(draft.line)}
            <textarea
              autoFocus
              className="block w-full rounded border border-border bg-background p-2"
              value={draft.text}
              onChange={(event) =>
                setDraft({ ...draft, text: event.target.value })
              }
            />
          </label>
          {stale(draft) && (
            <p role="alert">
              {t("Diff hat sich geändert. Bitte Zeile erneut auswählen.")}
            </p>
          )}
          <Button
            type="submit"
            size="sm"
            isDisabled={!draft.text.trim() || stale(draft)}
          >
            {t("Kommentar hinzufügen")}
          </Button>{" "}
          <Button type="button" size="sm" onPress={() => setDraft(undefined)}>
            {t("Abbrechen")}
          </Button>
        </form>
      )}
      {comments.length > 0 && (
        <>
          <ul className="space-y-2">
            {comments.map((comment, index) => (
              <li
                key={index}
                className="rounded border border-border p-2 text-sm"
              >
                <p>
                  {comment.change.path} · {location(comment.line)}
                </p>
                <p className="whitespace-pre-wrap break-words">
                  {comment.text}
                </p>
                {stale(comment) && (
                  <p role="alert">
                    {t("Diff hat sich geändert. Bitte Zeile erneut auswählen.")}
                  </p>
                )}
                <Button
                  size="sm"
                  onPress={() =>
                    setComments(comments.filter((_, i) => i !== index))
                  }
                >
                  {t("Entfernen")}
                </Button>
              </li>
            ))}
          </ul>
          <Button
            isDisabled={!onSend || Boolean(draft) || comments.some(stale)}
            onPress={send}
          >
            {t("Review als Nachricht senden")}
          </Button>
        </>
      )}
    </section>
  );
}
