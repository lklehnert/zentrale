import { Button } from "@heroui/react";
import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { createPortal } from "react-dom";

import { AgentConversation } from "./agent-conversation";
import { useAPI } from "./api";
import { ChatInput, ChatInputBar } from "./chat-input";
import { FullscreenDialogHeader } from "./fullscreen-dialog";
import type { Message } from "./generated";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { loadRust } from "./rust";
import { Failure } from "./ui";
import { WorkingIndicator } from "./working-indicator";

type Exchange = {
  id: string;
  question: string;
  answer: string;
  createdAt: string;
};
type State = "connecting" | "ready" | "closed";

type Session = { submit(text: string): void; free(): void };
type View = {
  ready: boolean;
  closed: boolean;
  busy: boolean;
  error: string;
  sent: boolean;
  index?: number;
  item?: Omit<Exchange, "createdAt">;
};

// The drawer owns the socket and all its messages. No draft, input receipt or
// transcript entry survives closing, and reconnect never replays a question.
export function SideConversation({
  agentId,
  initialQuestion,
  onClose,
}: {
  agentId: string;
  initialQuestion: string;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const heading = useId();
  const translator = useRef(t);
  translator.current = t;
  const [state, setState] = useState<State>("connecting");
  const [question, setQuestion] = useState("");
  const [exchanges, setExchanges] = useState<Exchange[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const session = useRef<Session | null>(null);
  const initial = useRef(initialQuestion);
  const scroll = useRef<HTMLDivElement>(null);
  const transcript = useRef<HTMLDivElement>(null);
  const followsOutput = useRef(true);
  const [following, setFollowing] = useState(true);
  const messages = useMemo(
    () =>
      exchanges.flatMap(({ id, question, answer, createdAt }) => {
        const message = (
          role: string,
          content: string,
          index: number,
        ): Message => ({
          id: `side-${id}-${index}`,
          lineageId: "",
          agentId,
          role,
          content,
          createdAt,
          activities: [],
          attachments: [],
          callId: "",
          change: null,
          changes: [],
          toolCommand: null,
          toolName: "",
          wire: "",
        });
        return answer
          ? [message("user", question, 0), message("assistant", answer, 1)]
          : [message("user", question, 0)];
      }),
    [agentId, exchanges],
  );
  const latest = () => {
    followsOutput.current = true;
    setFollowing(true);
    if (scroll.current) scroll.current.scrollTop = scroll.current.scrollHeight;
  };

  const submit = (text: string) => session.current?.submit(text);
  useEffect(() => {
    let active = true;
    const diagnosis = new AbortController();
    const check = (path: string) => {
      const timer = setTimeout(() => diagnosis.abort(), 5000);
      void api
        .fetch(path, { method: "HEAD", signal: diagnosis.signal })
        .catch(() => {})
        .finally(() => clearTimeout(timer));
    };
    // While Wasm loads there is no socket to receive pagehide yet.
    const abandon = () => {
      active = false;
      initial.current = "";
      setState("closed");
    };
    addEventListener("pagehide", abandon, { once: true });
    void loadRust()
      .then((rust) => {
        removeEventListener("pagehide", abandon);
        if (!active) return;
        session.current = rust.SideChat.open(
          agentId,
          initial.current,
          (raw: string) => {
            if (!active) return;
            const view: View = JSON.parse(raw);
            setState(
              view.closed ? "closed" : view.ready ? "ready" : "connecting",
            );
            setError(view.error ? translator.current(view.error) : "");
            setBusy(view.busy);
            if (view.sent) {
              latest();
              setQuestion("");
            }
            const { index, item } = view;
            if (index !== undefined && item) {
              setExchanges((previous) => {
                const next = previous.slice();
                next[index] = {
                  ...item,
                  createdAt:
                    previous[index]?.createdAt ?? new Date().toISOString(),
                };
                return next;
              });
            }
          },
          check,
        );
        initial.current = "";
      })
      .catch(() => {
        if (active) {
          setState("closed");
          setError(translator.current("Nebenfrage fehlgeschlagen."));
        }
      });
    return () => {
      active = false;
      removeEventListener("pagehide", abandon);
      diagnosis.abort();
      session.current?.free();
      session.current = null;
    };
  }, [agentId, api]);

  useLayoutEffect(() => {
    const container = scroll.current;
    const content = transcript.current;
    if (!container || !content) return;
    const observer = new ResizeObserver(() => {
      if (followsOutput.current) container.scrollTop = container.scrollHeight;
    });
    observer.observe(container);
    observer.observe(content);
    return () => observer.disconnect();
  }, []);

  return createPortal(
    <section
      role="dialog"
      data-side-drawer
      aria-labelledby={heading}
      className="fixed inset-y-0 right-0 z-50 flex h-dvh w-[var(--side-drawer-width,100%)] flex-col overflow-hidden border-l border-border bg-surface shadow-xl"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.nativeEvent.isComposing) {
          event.stopPropagation();
          onClose();
        }
      }}
    >
      <FullscreenDialogHeader
        title={t("Nebenfrage (/side)")}
        titleId={heading}
        onClose={onClose}
      />
      <div
        ref={scroll}
        role="region"
        aria-label={t("Nebenunterhaltung")}
        tabIndex={0}
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4"
        onScroll={(event) => {
          const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
          const atEnd = scrollHeight - scrollTop - clientHeight <= 2;
          followsOutput.current = atEnd;
          setFollowing(atEnd);
        }}
      >
        <div
          ref={transcript}
          className="mx-auto min-w-0 max-w-[96rem] py-6 sm:py-8"
        >
          {messages.length > 0 ? (
            <AgentConversation messages={messages} working={busy} />
          ) : (
            state === "ready" && (
              <div className="flex min-h-[calc(100dvh-19rem)] flex-col items-center justify-center px-3 py-8 text-center">
                <h2 className="text-2xl font-medium tracking-tight">
                  {t("Was möchtest du zum Hauptthread wissen?")}
                </h2>
              </div>
            )
          )}
          {busy && (
            <WorkingIndicator
              label={t(
                exchanges.at(-1)?.answer
                  ? "Schreibt …"
                  : "Antwort wird vorbereitet …",
              )}
            />
          )}
          {state === "connecting" && (
            <WorkingIndicator label={t("Nebenunterhaltung wird geöffnet …")} />
          )}
          {state === "closed" && (
            <p role="status" className="text-sm text-muted">
              {t(
                "Nebenunterhaltung beendet. Für weitere Fragen den Drawer neu öffnen.",
              )}
            </p>
          )}
        </div>
      </div>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          event.stopPropagation();
          submit(question);
        }}
        className="shrink-0 bg-surface px-4 pt-2 pb-[max(0.75rem,env(safe-area-inset-bottom))]"
      >
        <div className="relative mx-auto max-w-[96rem]">
          {!following && (
            <Button
              isIconOnly
              size="sm"
              aria-label={t("Zu neuesten Einträgen ↓")}
              className="absolute -top-10 right-1.5 size-8 min-h-8 min-w-8 rounded-full border border-border bg-surface text-muted shadow-none"
              variant="secondary"
              onPress={latest}
            >
              <Icon name="down" className="size-3.5" />
            </Button>
          )}
          <Failure message={error} />
          <ChatInputBar
            sendLabel={t("Nebenfrage senden")}
            isSendDisabled={state !== "ready" || busy || !question.trim()}
          >
            {state !== "connecting" && (
              <ChatInput
                autoFocus
                label={t("Frage zum Hauptthread")}
                value={question}
                onChange={setQuestion}
                isDisabled={state === "closed"}
                onSend={() => submit(question)}
              />
            )}
          </ChatInputBar>
        </div>
      </form>
    </section>,
    document.body,
  );
}
