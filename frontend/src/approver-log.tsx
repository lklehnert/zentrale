import { lazy, Suspense, useLayoutEffect, useMemo, useRef } from "react";
import { createPortal } from "react-dom";

import { AgentConversation } from "./agent-conversation";
import { useAPI, useQuery } from "./api";
import type { Message } from "./generated";
import { useI18n } from "./preferences";
import { loadRust } from "./rust";
import { Failure, Loading } from "./ui";

type Props = {
  messages: Message[];
  parentId: string;
  reviewer: string;
  working: boolean;
  onInspect: (wire: string) => void;
};

// Keep the transcript's interactive step controls in their existing context.
// The shared Rust log decides where each group belongs and which receipt to show.
const Log = lazy(async () => {
  const { audit_query, audit_view } = await loadRust();
  const query = audit_query();
  return {
    default: function Log({
      messages,
      parentId,
      reviewer,
      working,
      onInspect,
    }: Props) {
      const api = useAPI();
      const { locale, showDiagnostics } = useI18n();
      const host = useRef<HTMLDivElement>(null);
      const { data, error } = useQuery<Record<string, unknown>>(
        query,
        { id: parentId },
        { enabled: !!parentId },
      );
      const input = JSON.stringify({
        ...data,
        reviewer,
        working,
        messages: messages.map(({ id, role, content, createdAt, callId }) => ({
          id,
          role,
          createdAt,
          callId,
          content: role === "event" || role === "assistant" ? content : "",
        })),
      });
      const body = useMemo(() => {
        const view = document.createElement("div");
        audit_view(view, input, locale === "en", showDiagnostics);
        return view;
      }, [input, locale, showDiagnostics]);
      useLayoutEffect(() => {
        host.current?.replaceChildren(body);
        return () => body.remove();
      }, [body]);
      return (
        <>
          <Failure message={error} onRetry={() => api.refresh()} />
          <div ref={host} />
          {Array.from(
            body.querySelectorAll<HTMLElement>("[data-steps]"),
            (node) => {
              const [from, to] = node.dataset.steps!.split(" ").map(Number);
              return createPortal(
                <AgentConversation
                  messages={messages.slice(from, to)}
                  working={node.dataset.working === "true"}
                  onInspect={onInspect}
                />,
                node,
                node.dataset.steps,
              );
            },
          )}
        </>
      );
    },
  };
});

export function ApproverLog(props: Props) {
  return (
    <Suspense fallback={<Loading />}>
      <Log {...props} />
    </Suspense>
  );
}
