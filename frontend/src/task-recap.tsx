import { useEffect, useRef, useState } from "react";
import type { Message } from "./generated";
import type { Transcript } from "./agent-transcript";
import { parseJSON } from "./agent-activity";
import { record } from "./activity-values";
import { useI18n } from "./preferences";

export function jumpToTaskItem(id: string) {
  const item = document.getElementById(id);
  item?.scrollIntoView({ block: "center" });
  item?.focus({ preventScroll: true });
}

export function TaskRecap({
  data,
  messages,
  userId,
  onJob,
}: {
  data: Transcript;
  messages: Message[];
  userId: string;
  onJob: (id: string) => void;
}) {
  const { t } = useI18n();
  const key = `zentrale-task-visit:${userId}:${data.agent.id}`;
  const [since] = useState(() => {
    try {
      return Number(localStorage.getItem(key)) || 0;
    } catch {
      return 0;
    }
  });
  const lastSeen = useRef(Date.now());
  useEffect(() => {
    const save = () => {
      try {
        localStorage.setItem(
          key,
          String(
            Math.max(lastSeen.current, Number(localStorage.getItem(key)) || 0),
          ),
        );
      } catch {
        /* Optional local history. */
      }
    };
    const visibility = () => {
      if (document.visibilityState === "hidden") save();
      else lastSeen.current = Date.now();
    };
    document.addEventListener("visibilitychange", visibility);
    window.addEventListener("pagehide", save);
    return () => {
      document.removeEventListener("visibilitychange", visibility);
      window.removeEventListener("pagehide", save);
      save();
    };
  }, [key]);
  const result = messages.reduce<
    { id: string; time: number; text: string } | undefined
  >((latest, message) => {
    const time = Date.parse(message.createdAt);
    if (!(time > since) || (latest && time < latest.time)) return latest;

    let text = "";
    if (message.role === "assistant") {
      text = message.content;
    } else if (message.role === "event") {
      const report = record(parseJSON(message.content));
      if (report.kind === "subagent_report" && typeof report.text === "string")
        text = report.text;
    }
    return text.trim() ? { id: message.id, time, text } : latest;
  }, undefined);
  const question = data.questions.find((item) => item.status === "open");
  const test = data.jobs
    .filter(
      (job) =>
        Date.parse(job.startedAt) > since &&
        /(?:\b(?:go|npm|pnpm|cargo|bun|yarn)\s+(?:run\s+)?test\b|\b(?:pytest|playwright|vitest)\b)/.test(
          job.command,
        ),
    )
    .sort((a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt))[0];
  if (!data.goal && !result && !question && !test) return null;

  return (
    <details className="mx-auto mt-3 max-w-[96rem] rounded-lg border border-border p-3 text-sm">
      <summary className="cursor-pointer font-medium">
        {t(since ? "Stand seit deinem letzten Besuch" : "Aktueller Stand")}
      </summary>
      <ul className="mt-2 space-y-2">
        {data.goal && (
          <li>
            <strong>{t("Ziel")}: </strong>
            {data.goal.objective}
          </li>
        )}
        {result && (
          <li>
            <button
              type="button"
              className="underline"
              onClick={() => jumpToTaskItem(`recap-message-${result.id}`)}
            >
              {t("Letztes Ergebnis")}
            </button>
            <p className="line-clamp-3 whitespace-pre-wrap break-words text-muted">
              {result.text.slice(0, 1000)}
            </p>
          </li>
        )}
        {question && (
          <li>
            <button
              type="button"
              className="underline"
              onClick={() => jumpToTaskItem(`task-question-${question.id}`)}
            >
              {t("Offene Rückfrage")}: {question.title}
            </button>
          </li>
        )}
        {test && (
          <li>
            <button
              type="button"
              className="underline"
              onClick={() => onJob(test.id)}
            >
              {t("Letzter Testlauf")}
            </button>{" "}
            <span className="break-all text-muted">
              {test.status} · {test.command.slice(0, 200)}
            </span>
          </li>
        )}
      </ul>
    </details>
  );
}
