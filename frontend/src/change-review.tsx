import { Button } from "@heroui/react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import {
  Dialog,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
} from "react-aria-components";

import { type API, useAPI } from "./api";
import { ChangeFileIcon } from "./change-file-icon";
import { DiffStats } from "./diff-presentation";
import { FileDiffContent, type DiffLine } from "./file-diff";
import { FullscreenDialogHeader } from "./fullscreen-dialog";
import type { FileChange } from "./generated";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { Failure, Loading, useAction } from "./ui";

type Comment = { change: FileChange; line: DiffLine; text: string };
type LineCounts = { added: number; removed: number; binary?: boolean };

type WorkspaceChanges = {
  files: {
    path: string;
    status: string;
    repository: string;
    stats?: LineCounts;
  }[];
  repositories: {
    path: string;
    branch: string;
    revision: string;
    pushTarget: string;
    canPush: boolean;
  }[];
  truncated: boolean;
  diff: FileChange | null;
  diffs?: FileChange[];
};
type PatchResult = { change?: FileChange; error?: string };
type ReviewSnapshot = {
  workspace: WorkspaceChanges;
  patches: Map<string, PatchResult>;
};

function reviewSnapshot(workspace: WorkspaceChanges): ReviewSnapshot {
  return {
    workspace,
    patches: new Map(
      workspace.diffs?.map((change) => [change.path, { change }]),
    ),
  };
}

async function loadChanges(
  api: API,
  url: string,
  options?: RequestInit,
): Promise<WorkspaceChanges> {
  const response = await api.fetch(url, options);
  const result = await response.json();
  if (!response.ok)
    throw new Error(result.message || "Git-Änderungen nicht verfügbar.");
  return result;
}

function location(line: DiffLine) {
  return line.newLine === undefined
    ? `old:${line.oldLine}`
    : `new:${line.newLine}`;
}

function ReviewStats({
  counts,
  change,
  status,
}: {
  counts?: LineCounts;
  change?: FileChange;
  status?: string;
}) {
  const { t } = useI18n();
  if (counts?.binary || change?.notice === "binary") {
    return (
      <span className="shrink-0 text-[11px] text-muted">{t("Binärdatei")}</span>
    );
  }
  const stats =
    counts ??
    (change && !change.notice && !change.truncated ? change : undefined);
  return stats ? (
    <DiffStats added={stats.added} removed={stats.removed} compact />
  ) : (
    <span className="shrink-0 font-mono text-[11px] text-muted">
      {status?.trim()}
    </span>
  );
}

export function ChangeReview({
  agentId,
  readOnly,
  onClose,
  onSend,
}: {
  agentId: string;
  readOnly: boolean;
  onClose: () => void;
  onSend?: (text: string) => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const url = `/workspace-changes/${encodeURIComponent(agentId)}`;
  const action = useAction();
  const titleId = useId();
  const listId = useId();
  const fileTitle = useRef<HTMLHeadingElement>(null);
  const [path, setPath] = useState("");
  const [filesOpen, setFilesOpen] = useState(false);
  const [draft, setDraft] = useState<Comment>();
  const [comments, setComments] = useState<Comment[]>([]);
  const [snapshot, setSnapshot] = useState<ReviewSnapshot>();
  const workspace = snapshot?.workspace;
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState("");
  const [refresh, setRefresh] = useState({ selected: "" });
  const [repoPath, setRepoPath] = useState("");
  const [filter, setFilter] = useState("");
  const [commitMessage, setCommitMessage] = useState("");
  const [notice, setNotice] = useState("");
  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setLoadError("");
    void loadChanges(api, url + "?" + new URLSearchParams(refresh), {
      signal: controller.signal,
    })
      .then(
        (value) => {
          if (!controller.signal.aborted) setSnapshot(reviewSnapshot(value));
        },
        (error: Error) => {
          if (!controller.signal.aborted) setLoadError(error.message);
        },
      )
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });
    return () => controller.abort();
  }, [api, url, refresh]);

  const repository =
    workspace?.repositories.find((repo) => repo.path === repoPath) ??
    workspace?.repositories.find(
      (repo) => repo.path === workspace.files[0]?.repository,
    ) ??
    workspace?.repositories[0];
  const orderedFiles = useMemo(
    () =>
      (workspace?.files ?? [])
        .filter((file) => file.repository === repository?.path)
        .sort((a, b) => a.path.localeCompare(b.path)),
    [workspace, repository],
  );
  const selected =
    orderedFiles.find((file) => file.path === path) ??
    orderedFiles.find((file) => file.path === workspace?.diffs?.[0]?.path) ??
    orderedFiles[0];
  const selectedPath = selected?.path;
  const selectedPatch = selectedPath
    ? snapshot?.patches.get(selectedPath)
    : undefined;
  const change = selectedPatch?.change;
  const visibleFiles = useMemo(() => {
    const query = filter.trim().toLowerCase();
    return query
      ? orderedFiles.filter((file) => file.path.toLowerCase().includes(query))
      : orderedFiles;
  }, [orderedFiles, filter]);

  const reload = () => setRefresh({ selected: selectedPath ?? "" });
  useEffect(() => {
    if (!selectedPath || !workspace || selectedPatch || loading) return;
    const controller = new AbortController();
    const updateSnapshot = (
      update: (current: ReviewSnapshot) => ReviewSnapshot,
    ) => {
      if (!controller.signal.aborted)
        setSnapshot((current) =>
          current?.workspace === workspace ? update(current) : current,
        );
    };
    const cache = (result: PatchResult) =>
      updateSnapshot((current) => ({
        workspace,
        patches: new Map(current.patches).set(selectedPath, result),
      }));
    const fetchReview = (params: Record<string, string>) =>
      loadChanges(api, url + "?" + new URLSearchParams(params), {
        signal: controller.signal,
      });
    void fetchReview({ path: selectedPath })
      .then(async ({ diff }) => {
        if (diff) {
          cache({ change: diff });
          return;
        }
        const current = reviewSnapshot(
          await fetchReview({ selected: selectedPath }),
        );
        if (
          current.workspace.files.some((file) => file.path === selectedPath) &&
          !current.patches.has(selectedPath)
        ) {
          current.patches.set(selectedPath, {
            error: "Der Git-Diff konnte nicht geladen werden.",
          });
        }
        updateSnapshot(() => current);
      })
      .catch((error: Error) => cache({ error: error.message }));
    return () => controller.abort();
  }, [api, url, selectedPath, selectedPatch, workspace, loading]);

  const commentPath = ({ change, line }: Comment) =>
    `${change.path} · ${line.newLine === undefined ? t("Alte Zeile") + " " + line.oldLine : t("Neue Zeile") + " " + line.newLine}`;

  function git(operation: "commit" | "push") {
    if (!repository || readOnly || action.busy || loading) return;
    void action.run(
      async () => {
        setNotice("");
        const value = await loadChanges(api, url, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            action: operation,
            repository: repository.path,
            revision: repository.revision,
            message: operation === "commit" ? commitMessage.trim() : "",
          }),
        }).catch((error: unknown) => {
          reload();
          throw error;
        });
        setRepoPath(repository.path);
        setSnapshot(reviewSnapshot(value));
        if (operation === "commit") setCommitMessage("");
        setNotice(
          t(
            operation === "commit" ? "Commit erstellt." : "Push abgeschlossen.",
          ),
        );
      },
      operation,
      { announce: false },
    );
  }

  const send = () => {
    if (!onSend || !comments.length || draft) return;
    onSend(
      `Review feedback (line numbers refer to the reviewed diff snapshots, not the current workspace):\n${comments.map(({ change, line, text }) => `\n${JSON.stringify(change.path)} ${location(line)} · diff ${change.id}\nReviewed line: ${JSON.stringify(line.text)}\n${text}`).join("\n")}`,
    );
    setComments([]);
  };

  const feedback = (draft || comments.length > 0) && (
    <section
      aria-label={t("Zeilenkommentare")}
      className="shrink-0 border-t border-separator bg-surface"
    >
      <div className="max-h-[min(16rem,35dvh)] overflow-y-auto overscroll-contain px-3 [scrollbar-width:thin]">
        {draft && onSend && (
          <form
            className="space-y-2 py-3"
            onSubmit={(event) => {
              event.preventDefault();
              if (!draft.text.trim()) return;
              setComments([...comments, draft]);
              setDraft(undefined);
            }}
          >
            <label className="block min-w-0 text-xs text-muted">
              <span
                className="block truncate font-mono"
                title={commentPath(draft)}
              >
                {commentPath(draft)}
              </span>
              <textarea
                autoFocus
                rows={2}
                className="mt-1.5 block w-full resize-y rounded-lg border border-border bg-background px-2.5 py-2 text-sm text-foreground focus:border-accent focus:outline-none"
                value={draft.text}
                placeholder={t("Zeile kommentieren …")}
                onChange={(event) =>
                  setDraft({ ...draft, text: event.target.value })
                }
              />
            </label>
            <div className="flex flex-wrap justify-end gap-1.5">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onPress={() => setDraft(undefined)}
              >
                {t("Abbrechen")}
              </Button>
              <Button type="submit" size="sm" isDisabled={!draft.text.trim()}>
                {t("Kommentar hinzufügen")}
              </Button>
            </div>
          </form>
        )}
        {comments.length > 0 && (
          <ul
            className="divide-y divide-separator"
            aria-label={t("Vorgemerkte Kommentare")}
          >
            {comments.map((comment, index) => (
              <li
                key={index}
                className="flex min-w-0 items-start gap-2 py-2 text-sm"
              >
                <div className="min-w-0 flex-1">
                  <p
                    className="truncate font-mono text-xs text-muted"
                    title={commentPath(comment)}
                  >
                    {commentPath(comment)}
                  </p>
                  <p className="whitespace-pre-wrap break-words">
                    {comment.text}
                  </p>
                </div>
                <Button
                  isIconOnly
                  variant="ghost"
                  size="sm"
                  aria-label={t("Kommentar entfernen")}
                  className="size-8 min-w-8"
                  onPress={() =>
                    setComments(comments.filter((_, i) => i !== index))
                  }
                >
                  <Icon name="close" className="size-4" />
                </Button>
              </li>
            ))}
          </ul>
        )}
      </div>
      {comments.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-separator px-3 py-2">
          <span className="text-xs text-muted">
            {t(comments.length === 1 ? "1 Kommentar" : "{count} Kommentare", {
              count: comments.length,
            })}
          </span>
          <Button
            size="sm"
            isDisabled={!onSend || Boolean(draft)}
            onPress={send}
          >
            {t("Review als Nachricht senden")}
          </Button>
        </div>
      )}
    </section>
  );

  return (
    <ModalOverlay
      isOpen
      isDismissable={!draft && comments.length === 0 && !action.busy}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      className="fixed inset-0 z-(--z-index-overlay) flex h-(--visual-viewport-height) bg-black/35 pt-[max(0.5rem,env(safe-area-inset-top))] pr-[max(0.5rem,env(safe-area-inset-right))] pb-[max(0.5rem,env(safe-area-inset-bottom))] pl-[max(0.5rem,env(safe-area-inset-left))] motion-safe:data-[entering]:animate-[heroui-overlay-fade-in_120ms_ease-out] dark:bg-black/55"
    >
      <Modal className="flex min-w-0 flex-1 overflow-hidden rounded-2xl border border-separator bg-surface shadow-[0_16px_64px_-16px_rgba(0,0,0,0.5)]">
        <Dialog
          aria-labelledby={titleId}
          className="flex min-h-0 min-w-0 flex-1 flex-col outline-none"
        >
          <FullscreenDialogHeader
            titleId={titleId}
            title={t("Änderungen")}
            subtitle={
              repository && (
                <div className="flex min-w-0 items-center gap-2">
                  {workspace && workspace.repositories.length > 1 && (
                    <select
                      aria-label={t("Repository")}
                      className="max-w-[55%] rounded border border-separator bg-background px-1 text-xs text-foreground"
                      value={repository.path}
                      disabled={action.busy}
                      onChange={(event) => {
                        setRepoPath(event.target.value);
                        setPath("");
                        setFilter("");
                        setCommitMessage("");
                        setNotice("");
                        action.clearError();
                      }}
                    >
                      {workspace.repositories.map(({ path }) => (
                        <option key={path} value={path}>
                          {path === "." ? t("Projektverzeichnis") : path}
                        </option>
                      ))}
                    </select>
                  )}
                  <span className="truncate" title={repository.branch}>
                    {repository.branch || t("Kein Branch ausgecheckt")}
                  </span>
                </div>
              )
            }
            onClose={onClose}
            actions={
              <>
                <Button
                  isIconOnly
                  variant="ghost"
                  aria-label={t("Aktualisieren")}
                  className="size-11 min-w-11"
                  isDisabled={action.busy}
                  isPending={loading}
                  onPress={reload}
                >
                  <Icon
                    name="refresh"
                    className={
                      loading
                        ? "size-[18px] motion-safe:animate-spin"
                        : undefined
                    }
                  />
                </Button>
                {selected && (
                  <Button
                    isIconOnly
                    variant="ghost"
                    aria-label={t("Dateiliste")}
                    aria-controls={listId}
                    aria-expanded={filesOpen}
                    className="size-11 min-w-11 md:hidden"
                    onPress={() => setFilesOpen(!filesOpen)}
                  >
                    <Icon name="projects" />
                  </Button>
                )}
              </>
            }
          />
          {workspace?.truncated && (
            <p className="shrink-0 border-b border-separator px-3 py-2 text-xs text-muted">
              {t("Die Git-Dateiliste wurde gekürzt.")}
            </p>
          )}
          {selected && loadError && (
            <Failure message={loadError} onRetry={reload} />
          )}
          {selected ? (
            <div className="flex min-h-0 min-w-0 flex-1 flex-col md:grid md:grid-cols-[minmax(12rem,15.5rem)_minmax(0,1fr)]">
              <aside
                id={listId}
                className={`min-h-0 min-w-0 flex-col border-separator bg-background/45 md:flex md:border-r ${filesOpen ? "flex max-h-[35%] shrink-0 border-b md:max-h-none md:border-b-0" : "hidden"}`}
              >
                <div className="shrink-0 px-3 pt-3 pb-2">
                  <h3 className="text-xs font-medium text-muted">
                    {t(
                      orderedFiles.length === 1
                        ? "1 geänderte Datei"
                        : "{count} geänderte Dateien",
                      { count: orderedFiles.length },
                    )}
                  </h3>
                  {orderedFiles.length > 8 && (
                    <input
                      type="search"
                      aria-label={t("Dateien filtern")}
                      placeholder={t("Dateien filtern")}
                      className="mt-2 w-full min-w-0 rounded-md border border-border bg-background px-2 py-1.5 text-sm focus:border-accent focus:outline-none"
                      value={filter}
                      onChange={(event) => setFilter(event.target.value)}
                    />
                  )}
                </div>
                <ListBox
                  aria-label={t("Dateien")}
                  selectionMode="single"
                  disallowEmptySelection
                  selectedKeys={
                    visibleFiles.includes(selected) ? [selected.path] : []
                  }
                  items={visibleFiles}
                  renderEmptyState={() => (
                    <p className="px-2 py-3 text-xs text-muted">
                      {t("Keine passenden Dateien.")}
                    </p>
                  )}
                  className="min-h-0 overflow-y-auto overscroll-contain px-1.5 pb-2 outline-none [scrollbar-width:thin]"
                  onSelectionChange={(keys) => {
                    if (keys === "all") return;
                    const [key] = keys;
                    if (typeof key === "string") setPath(key);
                    if (filesOpen) {
                      setFilesOpen(false);
                      requestAnimationFrame(() => fileTitle.current?.focus());
                    }
                  }}
                >
                  {(file) => {
                    const relative = file.path;
                    const slash = relative.lastIndexOf("/");
                    return (
                      <ListBoxItem
                        id={file.path}
                        aria-label={relative}
                        textValue={relative}
                        className="flex min-h-11 cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 text-sm outline-none data-[focus-visible]:outline-2 data-[focus-visible]:-outline-offset-2 data-[focus-visible]:outline-focus data-[hovered]:bg-default/65 data-[selected]:bg-accent/12"
                      >
                        <ChangeFileIcon path={relative} />
                        <span className="min-w-0 flex-1" title={relative}>
                          <span className="block truncate font-medium">
                            {relative.slice(slash + 1)}
                          </span>
                          {slash >= 0 && (
                            <span className="block truncate text-xs text-muted">
                              {relative.slice(0, slash) || "/"}
                            </span>
                          )}
                        </span>
                        <ReviewStats
                          counts={file.stats}
                          change={snapshot?.patches.get(relative)?.change}
                          status={file.status}
                        />
                      </ListBoxItem>
                    );
                  }}
                </ListBox>
              </aside>
              <section className="flex min-h-0 min-w-0 flex-1 flex-col bg-background">
                <div className="flex min-h-11 shrink-0 items-center gap-2 border-b border-separator bg-surface px-3 text-xs">
                  <ChangeFileIcon path={selected.path} />
                  <h3
                    ref={fileTitle}
                    tabIndex={-1}
                    title={selected.path}
                    className="min-w-0 flex-1 truncate font-mono font-medium outline-none"
                  >
                    {selected.path}
                  </h3>
                  <ReviewStats counts={selected.stats} change={change} />
                </div>
                <div
                  key={selected.path + (change?.id ?? "")}
                  className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain py-1 [scrollbar-width:thin]"
                >
                  {change ? (
                    <FileDiffContent
                      change={change}
                      onLine={
                        onSend
                          ? (line) => setDraft({ change, line, text: "" })
                          : undefined
                      }
                      activeLine={
                        draft?.change.id === change.id ? draft.line : undefined
                      }
                    />
                  ) : selectedPatch?.error ? (
                    <Failure message={selectedPatch.error} onRetry={reload} />
                  ) : (
                    <div className="grid min-h-full place-content-center">
                      <Loading />
                    </div>
                  )}
                </div>
                {feedback}
              </section>
            </div>
          ) : loadError ? (
            <div className="flex-1 p-3">
              <Failure message={loadError} onRetry={reload} />
            </div>
          ) : !workspace ? (
            <div className="grid flex-1 place-content-center">
              <Loading />
            </div>
          ) : (
            <>
              <div className="flex flex-1 items-center justify-center gap-3 p-4 text-sm text-muted">
                <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-default/55">
                  <Icon name="file" />
                </span>
                <p>{t("Keine Git-Änderungen im Arbeitsbaum.")}</p>
              </div>
              {feedback}
            </>
          )}
          {repository && !readOnly && (
            <div className="shrink-0 space-y-2 border-t border-separator bg-surface p-3">
              <Failure message={action.error} />
              {notice && (
                <p role="status" className="text-sm text-success">
                  {notice}
                </p>
              )}
              <form
                className="flex flex-wrap items-center gap-2"
                onSubmit={(event) => {
                  event.preventDefault();
                  if (
                    orderedFiles.length &&
                    repository.branch &&
                    !workspace?.truncated &&
                    !loading &&
                    commitMessage.trim() &&
                    !action.busy
                  )
                    git("commit");
                }}
              >
                <input
                  aria-label={t("Commit-Nachricht")}
                  placeholder={t("Commit-Nachricht")}
                  className="min-h-9 min-w-32 flex-1 basis-full rounded-lg border border-border bg-background px-2.5 text-sm focus:border-accent focus:outline-none sm:basis-auto"
                  value={commitMessage}
                  maxLength={1000}
                  onChange={(event) => setCommitMessage(event.target.value)}
                />
                <Button
                  type="submit"
                  size="sm"
                  aria-label={t("Alle Änderungen committen")}
                  className="min-w-24 sm:min-w-0"
                  isPending={action.isPending("commit")}
                  isDisabled={
                    action.busy ||
                    loading ||
                    !orderedFiles.length ||
                    !repository.branch ||
                    workspace?.truncated ||
                    !commitMessage.trim()
                  }
                >
                  <span className="sm:hidden">Commit</span>
                  <span className="hidden sm:inline">
                    {t("Alle Änderungen committen")}
                  </span>
                </Button>
                {repository.pushTarget && (
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    className="min-w-0 max-w-full flex-1 sm:flex-none"
                    isPending={action.isPending("push")}
                    isDisabled={!repository.canPush || action.busy || loading}
                    onPress={() => git("push")}
                  >
                    <span className="truncate" title={repository.pushTarget}>
                      {t("{target} pushen", { target: repository.pushTarget })}
                    </span>
                  </Button>
                )}
              </form>
            </div>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
