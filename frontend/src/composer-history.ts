import { useEffect, useRef, type KeyboardEvent } from "react";
import { flushSync } from "react-dom";

import { useAPI } from "./api";
import type { AgentInput, Message } from "./generated";

const olderPrompts = `query($id:String!, $beforeId:String!){
  messages: recentMessages(agentId:$id, beforeId:$beforeId, promptsOnly:true) {id content}
}`;

type History = { entries: string[]; index: number; beforeId?: string };
type Prompt = Pick<Message, "id" | "content">;

function appendPrompts(entries: string[], prompts: string[]) {
  for (const prompt of prompts) {
    if (prompt.trim() && prompt !== entries.at(-1)) entries.push(prompt);
  }
}

export function useComposerHistory({
  agentId,
  inputs,
  messages,
  hasOlderMessages,
  setPrompt,
}: {
  agentId: string;
  inputs: AgentInput[];
  messages?: Message[];
  hasOlderMessages?: boolean;
  setPrompt: (text: string) => void;
}) {
  const api = useAPI();
  const browsing = useRef<History | null>(null);
  const pending = useRef<AbortController | null>(null);

  useEffect(() => () => pending.current?.abort(), []);

  function cancelPending() {
    pending.current?.abort();
    pending.current = null;
  }

  function reset() {
    cancelPending();
    browsing.current = null;
  }

  function startHistory(): History {
    const saved = (messages ?? []).filter((message) => message.role === "user");
    const savedIds = new Set(saved.map((message) => message.id));
    const submitted = new Map<string, string>();
    for (const input of [...inputs, ...api.inputs.forAgent(agentId)]) {
      if (!savedIds.has(input.id)) submitted.set(input.id, input.text);
    }

    const entries: string[] = [];
    appendPrompts(entries, [...submitted.values()].reverse());
    appendPrompts(
      entries,
      saved.reverse().map((message) => message.content),
    );
    return {
      entries,
      index: -1,
      beforeId: hasOlderMessages ? (saved.at(-1)?.id ?? "") : undefined,
    };
  }

  function recall(history: History, index: number, field: HTMLTextAreaElement) {
    history.index = index;
    browsing.current = index < 0 ? null : history;
    const text = history.entries[index] ?? "";
    flushSync(() => setPrompt(text));
    field.setSelectionRange(text.length, text.length);
  }

  async function loadOlder(
    history: History,
    index: number,
    field: HTMLTextAreaElement,
  ) {
    const controller = new AbortController();
    pending.current = controller;
    const { value, selectionStart } = field;
    try {
      while (
        index >= history.entries.length &&
        history.beforeId !== undefined
      ) {
        const { messages } = await api.query<{ messages: Prompt[] }>(
          olderPrompts,
          { id: agentId, beforeId: history.beforeId },
          controller.signal,
        );
        if (controller.signal.aborted) return;
        const oldest = messages.at(-1)?.id;
        history.beforeId =
          messages.length === 100 && oldest !== history.beforeId
            ? oldest
            : undefined;
        appendPrompts(
          history.entries,
          messages.map((message) => message.content),
        );
      }
      if (
        field === document.activeElement &&
        field.value === value &&
        field.selectionStart === selectionStart &&
        field.selectionEnd === selectionStart &&
        index < history.entries.length
      ) {
        recall(history, index, field);
      }
    } catch {
      // Keep the draft and let the next Up press retry the same page.
    } finally {
      if (pending.current === controller) pending.current = null;
    }
  }

  function navigate(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (
      (event.key !== "ArrowUp" && event.key !== "ArrowDown") ||
      event.defaultPrevented ||
      event.shiftKey ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey
    )
      return;

    const field = event.currentTarget;
    const { value, selectionStart, selectionEnd } = field;
    if (field.readOnly || field.disabled || selectionStart !== selectionEnd)
      return;

    const current = browsing.current;
    if (
      value !== "" &&
      (value !== current?.entries[current.index] ||
        (selectionStart !== 0 && selectionStart !== value.length))
    )
      return;

    const older = event.key === "ArrowUp";
    if (!older && (!current || current.index < 0)) return;
    const history = current ?? startHistory();
    const next = history.index + (older ? 1 : -1);
    if (next >= history.entries.length && history.beforeId === undefined)
      return;

    event.preventDefault();
    if (next < history.entries.length) {
      cancelPending();
      recall(history, next, field);
    } else if (!pending.current) {
      void loadOlder(history, next, field);
    }
  }

  return { navigate, cancelPending, reset };
}
