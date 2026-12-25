import { useLayoutEffect, useRef, useState } from "react";
import { useOptionalAPI } from "./api";
import type { Message, Goal } from "./generated";
import type { Transcript } from "./agent-transcript";
import { goalStatusLabels } from "./goal-format";
import { useI18n } from "./preferences";
import { loadRust } from "./rust";
import { Failure, Inspect } from "./ui";

export function jumpToTaskItem(id: string) {
  const item = document.getElementById(id);
  item?.scrollIntoView({ block: "center" });
  item?.focus({ preventScroll: true });
}

const disclosures = new WeakMap<object, Set<string>>();
const offline = new Set<string>();

export function HistoricalGoal({ goal }: { goal: Goal }) {
  const { t, locale } = useI18n();
  const api = useOptionalAPI();
  if (api && !disclosures.has(api)) disclosures.set(api, new Set());
  const expanded = api ? disclosures.get(api)! : offline;
  const host = useRef<HTMLDivElement>(null);
  const input = JSON.stringify(goal);
  useLayoutEffect(() => {
    let active = true;
    void loadRust()
      .then((rust) => {
        if (active) rust.historical_goal(host.current, input);
      })
      .catch(() => {
        if (active && host.current) host.current.textContent = goal.objective;
      });
    return () => {
      active = false;
    };
  }, [input, locale]);
  return (
    <section
      aria-label={t("Zielstatus")}
      className="my-4 rounded-lg bg-surface-secondary p-1"
    >
      <details
        open={expanded.has(goal.id)}
        onToggle={(e) => {
          if (e.currentTarget.open) expanded.add(goal.id);
          else expanded.delete(goal.id);
        }}
      >
        <summary
          role="button"
          className="flex min-h-11 cursor-pointer items-center gap-3 px-3 text-sm"
        >
          <span className="shrink-0 text-muted">{t("Arbeitsziel")}</span>
          <span className="min-w-0 flex-1 truncate">
            {goal.objective.slice(0, 180)}
          </span>
          <span
            className={
              goal.status === "complete" ? "text-success" : "text-muted"
            }
          >
            {t(goalStatusLabels[goal.status] ?? goal.status)}
          </span>
        </summary>
        <div ref={host} className="task-recap px-3 pb-3" />
      </details>
    </section>
  );
}

export function TaskRecap({
  data,
  messages,
  userId,
  onJob,
  open,
  onClose,
  readOnly,
}: {
  data: Transcript;
  messages: Message[];
  userId?: string;
  onJob: (id: string) => void;
  open: boolean;
  onClose: () => void;
  readOnly: boolean;
}) {
  const { t, locale } = useI18n();
  const [visit, setVisit] = useState<{
    title(): string;
    render(
      host: HTMLElement,
      source: string,
      jump: (kind: string, id: string) => void,
    ): void;
  }>();
  const [error, setError] = useState("");
  const host = useRef<HTMLDivElement>(null);
  const { agent, goal, questions, jobs, agentRunState } = data;
  useLayoutEffect(() => {
    let active = true;
    let release: (() => void) | undefined;
    void loadRust()
      .then((rust) => {
        if (!active) return;
        const view = new rust.Visit(userId ?? "", agent.id);
        setVisit(view);
        release = () => view.free();
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
      release?.();
    };
  }, [userId, agent.id]);
  const jump = useRef({ onJob, onClose });
  jump.current = { onJob, onClose };
  useLayoutEffect(() => {
    if (!open || !visit || !host.current) return;
    const source = JSON.stringify({
      agent: {
        id: agent.id,
        role: agent.role,
        status: agent.status,
        error: agent.error,
      },
      permission: readOnly ? "reader" : "editor",
      goal,
      agentRunState,
      questions,
      jobs,
      messages: messages
        .filter((m) => m.role === "assistant" || m.role === "event")
        .map(({ id, role, content, createdAt }) => ({
          id,
          role,
          content,
          createdAt,
        })),
    });
    try {
      visit.render(host.current, source, (kind: string, id: string) => {
        if (kind === "job") return jump.current.onJob(id);
        jump.current.onClose();
        requestAnimationFrame(() =>
          jumpToTaskItem(
            (kind === "message" ? "recap-message-" : "task-question-") + id,
          ),
        );
      });
      setError("");
    } catch (e) {
      setError(String(e));
    }
  }, [
    open,
    visit,
    locale,
    agent,
    goal,
    agentRunState,
    questions,
    jobs,
    messages,
    readOnly,
  ]);
  return open ? (
    <Inspect title={visit?.title() ?? t("Aktueller Stand")} onClose={onClose}>
      <Failure message={error} />
      <div ref={host} />
    </Inspect>
  ) : null;
}
