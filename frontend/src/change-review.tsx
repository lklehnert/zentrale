import { Button } from "@heroui/react";
import { useId, useMemo, useRef, useState } from "react";
import {
  Dialog,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
} from "react-aria-components";

import { DiffStats } from "./diff-presentation";
import { FileDiffContent, type DiffLine } from "./file-diff";
import { FullscreenDialogHeader } from "./fullscreen-dialog";
import type { FileChange, Message } from "./generated";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { useProjectPath } from "./project-path";

type Comment = { change: FileChange; line: DiffLine; text: string };

export function reviewFiles(messages: Message[]) {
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
  files,
  onClose,
  onSend,
}: {
  files: Map<string, FileChange>;
  onClose: () => void;
  onSend?: (text: string) => void;
}) {
  const { t } = useI18n();
  const projectPath = useProjectPath();
  const titleId = useId();
  const listId = useId();
  const fileTitle = useRef<HTMLHeadingElement>(null);
  const [path, setPath] = useState(() => files.keys().next().value ?? "");
  const [filesOpen, setFilesOpen] = useState(false);
  const [draft, setDraft] = useState<Comment>();
  const [comments, setComments] = useState<Comment[]>([]);
  const orderedFiles = useMemo(
    () => [...files.values()].sort((a, b) => a.path.localeCompare(b.path)),
    [files],
  );
  const selected = files.get(path) ?? orderedFiles[0];
  const stale = (comment: Comment) =>
    !sameRevision(comment.change, files.get(comment.change.path));
  const draftStale = draft ? stale(draft) : false;
  const hasStaleComments = comments.some(stale);
  const commentPath = ({ change, line }: Comment) =>
    `${projectPath(change.path)} · ${line.newLine === undefined ? t("Alte Zeile") + " " + line.oldLine : t("Neue Zeile") + " " + line.newLine}`;

  const send = () => {
    if (!onSend || !comments.length || hasStaleComments || draft) return;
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
              if (!draft.text.trim() || draftStale) return;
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
            {draftStale && (
              <p className="text-xs text-danger" role="alert">
                {t("Diff hat sich geändert. Bitte Zeile erneut auswählen.")}
              </p>
            )}
            <div className="flex flex-wrap justify-end gap-1.5">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onPress={() => setDraft(undefined)}
              >
                {t("Abbrechen")}
              </Button>
              <Button
                type="submit"
                size="sm"
                isDisabled={!draft.text.trim() || draftStale}
              >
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
                  {stale(comment) && (
                    <p className="text-xs text-danger" role="alert">
                      {t(
                        "Diff hat sich geändert. Bitte Zeile erneut auswählen.",
                      )}
                    </p>
                  )}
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
            isDisabled={!onSend || Boolean(draft) || hasStaleComments}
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
      isDismissable={!draft && comments.length === 0}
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
              selected && (
                <span
                  title={t(
                    "Letzte aufgezeichnete Änderung pro Datei im geladenen Verlauf.",
                  )}
                >
                  {t(
                    files.size === 1
                      ? "1 Datei im Verlauf"
                      : "{count} Dateien im Verlauf",
                    { count: files.size },
                  )}
                </span>
              )
            }
            onClose={onClose}
            actions={
              selected && (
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
              )
            }
          />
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
                    const relative = projectPath(file.path);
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
                          <DiffStats
                            added={file.added}
                            removed={file.removed}
                            compact
                          />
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
                    {projectPath(selected.path)}
                  </h3>
                  <DiffStats
                    added={selected.added}
                    removed={selected.removed}
                    compact
                  />
                </div>
                <div
                  key={selected.path + selected.id}
                  className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain py-1 [scrollbar-width:thin]"
                >
                  <FileDiffContent
                    change={selected}
                    onLine={
                      onSend
                        ? (line) =>
                            setDraft({ change: selected, line, text: "" })
                        : undefined
                    }
                    activeLine={
                      draft?.change.path === selected.path && !draftStale
                        ? draft.line
                        : undefined
                    }
                  />
                </div>
                {feedback}
              </section>
            </div>
          ) : (
            <>
              <div className="flex items-center gap-3 p-4 text-sm text-muted">
                <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-default/55">
                  <Icon name="file" />
                </span>
                <p>{t("Keine aufgezeichneten Dateiänderungen.")}</p>
              </div>
              {feedback}
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
