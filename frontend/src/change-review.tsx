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
import { DiffStats } from "./diff-presentation";
import { FileDiffContent, type DiffLine } from "./file-diff";
import { FullscreenDialogHeader } from "./fullscreen-dialog";
import type { FileChange } from "./generated";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { Failure, Loading, useAction } from "./ui";

type Comment = { change: FileChange; line: DiffLine; text: string };

type WorkspaceChanges = {
  files: { path: string; status: string; repository: string }[];
  repositories: {
    path: string;
    branch: string;
    revision: string;
    pushTarget: string;
    canPush: boolean;
  }[];
  truncated: boolean;
  diff: FileChange | null;
};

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
  const [workspace, setWorkspace] = useState<WorkspaceChanges>();
  const [loadError, setLoadError] = useState("");
  const [revision, setRevision] = useState(0);
  const [repoPath, setRepoPath] = useState("");
  const [commitMessage, setCommitMessage] = useState("");
  const [notice, setNotice] = useState("");
  const [patch, setPatch] = useState<{
    path: string;
    workspace: WorkspaceChanges;
    change?: FileChange | null;
    error?: string;
  }>();

  useEffect(() => {
    const controller = new AbortController();
    setLoadError("");
    void loadChanges(api, url, { signal: controller.signal }).then(
      (value) => {
        if (!controller.signal.aborted) setWorkspace(value);
      },
      (error: Error) => {
        if (!controller.signal.aborted) setLoadError(error.message);
      },
    );
    return () => controller.abort();
  }, [api, url, revision]);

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
    orderedFiles.find((file) => file.path === path) ?? orderedFiles[0];
  const selectedPath = selected?.path;
  useEffect(() => {
    if (!selectedPath || !workspace) return;
    const controller = new AbortController();
    void loadChanges(
      api,
      url + "?" + new URLSearchParams({ path: selectedPath }),
      {
        signal: controller.signal,
      },
    ).then(
      ({ diff }) => {
        if (!controller.signal.aborted)
          setPatch({ path: selectedPath, workspace, change: diff });
      },
      (error: Error) => {
        if (!controller.signal.aborted)
          setPatch({ path: selectedPath, workspace, error: error.message });
      },
    );
    return () => controller.abort();
  }, [api, url, selectedPath, workspace]);

  const selectedPatch =
    patch?.path === selectedPath && patch?.workspace === workspace
      ? patch
      : undefined;
  const change = selectedPatch?.change;
  const commentPath = ({ change, line }: Comment) =>
    `${change.path} · ${line.newLine === undefined ? t("Alte Zeile") + " " + line.oldLine : t("Neue Zeile") + " " + line.newLine}`;

  function git(operation: "commit" | "push") {
    if (!repository || readOnly || action.busy) return;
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
          setRevision((value) => value + 1);
          throw error;
        });
        setRepoPath(repository.path);
        setWorkspace(value);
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
      className={`fixed inset-0 z-(--z-index-overlay) flex h-(--visual-viewport-height) items-start justify-center bg-black/35 px-3 pt-[max(0.75rem,env(safe-area-inset-top))] pb-3 motion-safe:data-[entering]:animate-[heroui-overlay-fade-in_120ms_ease-out] sm:px-6 dark:bg-black/55 ${selected ? "sm:pt-[clamp(1rem,6dvh,4rem)]" : "sm:pt-[clamp(2rem,14dvh,8rem)]"}`}
    >
      <Modal
        className={`flex max-h-full w-full overflow-hidden rounded-2xl border border-separator bg-surface shadow-[0_16px_64px_-16px_rgba(0,0,0,0.5)] ${selected ? "h-full max-w-[72rem] md:h-auto md:max-h-[min(49rem,100%)] md:min-h-[min(24rem,100%)]" : "max-w-md"}`}
      >
        <Dialog
          aria-labelledby={titleId}
          className="flex min-h-0 min-w-0 flex-1 flex-col outline-none"
        >
          <FullscreenDialogHeader
            titleId={titleId}
            title={t("Änderungen")}
            subtitle={
              repository && (repository.branch || t("Kein Branch ausgecheckt"))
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
                  onPress={() => setRevision((value) => value + 1)}
                >
                  <Icon name="refresh" />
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
          {workspace && workspace.repositories.length > 1 && (
            <label className="flex shrink-0 items-center gap-2 border-b border-separator px-3 py-2 text-sm text-muted">
              <span>{t("Repository")}</span>
              <select
                className="min-w-0 flex-1 rounded-md border border-border bg-background px-2 py-1 text-foreground"
                value={repository?.path}
                disabled={action.busy}
                onChange={(event) => {
                  setRepoPath(event.target.value);
                  setPath("");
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
            </label>
          )}
          {workspace?.truncated && (
            <p className="shrink-0 border-b border-separator px-3 py-2 text-xs text-muted">
              {t("Die Git-Dateiliste wurde gekürzt.")}
            </p>
          )}
          {selected && loadError && (
            <Failure
              message={loadError}
              onRetry={() => setRevision((value) => value + 1)}
            />
          )}
          {selected ? (
            <div className="flex min-h-0 min-w-0 flex-1 flex-col md:grid md:grid-cols-[minmax(12rem,15.5rem)_minmax(0,1fr)]">
              <aside
                id={listId}
                className={`min-h-0 min-w-0 flex-col border-separator bg-background/45 md:flex md:border-r ${filesOpen ? "flex max-h-[35%] shrink-0 border-b md:max-h-none md:border-b-0" : "hidden"}`}
              >
                <h3 className="shrink-0 px-3 pt-3 pb-1 text-xs font-medium text-muted">
                  {t("Dateien")}
                </h3>
                <ListBox
                  aria-label={t("Dateien")}
                  selectionMode="single"
                  disallowEmptySelection
                  selectedKeys={[selected.path]}
                  items={orderedFiles}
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
                        <Icon
                          name="file"
                          className={`size-4 ${file.path === selected.path ? "text-accent" : "text-muted"}`}
                        />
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
                        <span className="shrink-0 font-mono text-[11px] tabular-nums">
                          {file.status.trim()}
                        </span>
                      </ListBoxItem>
                    );
                  }}
                </ListBox>
              </aside>
              <section className="flex min-h-0 min-w-0 flex-1 flex-col bg-background">
                <div className="flex min-h-11 shrink-0 items-center gap-2 border-b border-separator bg-surface px-3 text-xs">
                  <Icon name="file" className="size-4 text-muted" />
                  <h3
                    ref={fileTitle}
                    tabIndex={-1}
                    title={selected.path}
                    className="min-w-0 flex-1 truncate font-mono font-medium outline-none"
                  >
                    {selected.path}
                  </h3>
                  {change && (
                    <DiffStats
                      added={change.added}
                      removed={change.removed}
                      compact
                    />
                  )}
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
                    <Failure
                      message={selectedPatch.error}
                      onRetry={() => setRevision((value) => value + 1)}
                    />
                  ) : selectedPatch ? (
                    <p className="p-3 text-sm text-muted">
                      {t("Diese Datei hat keinen aktuellen Diff.")}
                    </p>
                  ) : (
                    <Loading />
                  )}
                </div>
                {feedback}
              </section>
            </div>
          ) : loadError ? (
            <div className="p-3">
              <Failure
                message={loadError}
                onRetry={() => setRevision((value) => value + 1)}
              />
            </div>
          ) : !workspace ? (
            <Loading />
          ) : (
            <>
              <div className="flex items-center gap-3 p-4 text-sm text-muted">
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
                    commitMessage.trim() &&
                    !action.busy
                  )
                    git("commit");
                }}
              >
                <input
                  aria-label={t("Commit-Nachricht")}
                  placeholder={t("Commit-Nachricht")}
                  className="min-h-9 min-w-32 flex-1 rounded-lg border border-border bg-background px-2.5 text-sm focus:border-accent focus:outline-none"
                  value={commitMessage}
                  maxLength={1000}
                  onChange={(event) => setCommitMessage(event.target.value)}
                />
                <Button
                  type="submit"
                  size="sm"
                  isPending={action.isPending("commit")}
                  isDisabled={
                    action.busy ||
                    !orderedFiles.length ||
                    !repository.branch ||
                    workspace?.truncated ||
                    !commitMessage.trim()
                  }
                >
                  {t("Alle Änderungen committen")}
                </Button>
                {repository.pushTarget && (
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    isPending={action.isPending("push")}
                    isDisabled={!repository.canPush || action.busy}
                    onPress={() => git("push")}
                  >
                    {t("{target} pushen", { target: repository.pushTarget })}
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
