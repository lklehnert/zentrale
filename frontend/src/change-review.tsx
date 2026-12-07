import { useState } from "react";
import { Button } from "@heroui/react";
import { FileDiff, type DiffLine } from "./file-diff";
import type { FileChange, Message } from "./generated";
import { useI18n } from "./preferences";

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
  messages,
  onSend,
}: {
  messages: Message[];
  onSend?: (text: string) => void;
}) {
  const { t } = useI18n();
  const files = reviewFiles(messages);
  const [path, setPath] = useState("");
  const [draft, setDraft] = useState<Comment>();
  const [comments, setComments] = useState<Comment[]>([]);
  const selected = files.get(path) ?? files.values().next().value;
  const stale = (comment: Comment) =>
    !sameRevision(comment.change, files.get(comment.change.path));

  const send = () => {
    if (!onSend || !comments.length || comments.some(stale) || draft) return;
    onSend(
      `Review feedback (line numbers refer to the reviewed diff snapshots, not the current workspace):\n${comments.map(({ change, line, text }) => `\n${JSON.stringify(change.path)} ${location(line)} · diff ${change.id}\nReviewed line: ${JSON.stringify(line.text)}\n${text}`).join("\n")}`,
    );
    setComments([]);
  };

  return (
    <section className="space-y-3" aria-label={t("Änderungen")}>
      <p className="text-sm text-muted">
        {t("Letzte aufgezeichnete Änderung pro Datei im geladenen Verlauf.")}
      </p>
      {!selected ? (
        <p>{t("Keine aufgezeichneten Dateiänderungen.")}</p>
      ) : (
        <>
          <label className="block text-sm">
            {t("Datei")}
            <select
              className="ml-2 max-w-full rounded border border-border bg-background p-2"
              value={selected.path}
              onChange={(event) => setPath(event.target.value)}
            >
              {[...files.keys()].sort().map((file) => (
                <option key={file}>{file}</option>
              ))}
            </select>
          </label>
          <FileDiff
            key={selected.path + selected.id}
            change={selected}
            onLine={
              onSend
                ? (line) => setDraft({ change: selected, line, text: "" })
                : undefined
            }
          />
        </>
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
