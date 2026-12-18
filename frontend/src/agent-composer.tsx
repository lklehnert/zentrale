import { Button } from "@heroui/react";
import { memo, useEffect, useRef, useState, type Ref } from "react";
import { useAPI } from "./api";
import { useDraft } from "./drafts";
import type { AgentInput, Message } from "./generated";
import type { ModelSelection } from "./model-selection";
import { useI18n } from "./preferences";
import { Failure, useAction } from "./ui";
import { AgentInbox } from "./agent-inbox";
import { ChatInput } from "./chat-input";
import { Icon } from "./icons";
import { useComposerAttachments } from "./composer-attachments";
import { SideConversation } from "./side-conversation";
import { composerCommand } from "./composer-commands";
import { ComposerCommandMenu } from "./composer-command-menu";
import { useComposerHistory } from "./composer-history";
import { useSessionUser } from "./session";

// Keystrokes stay in this small subtree, never in the transcript owner.
export const AgentComposer = memo(function AgentComposer({
  agentId,
  inputs,
  messages,
  hasOlderMessages,
  following,
  latest,
  composerRef,
  autoFocus,
  persistDraft = true,
  shortChat = false,
  initialChatModel,
  onShortChatStarted,
}: {
  agentId: string;
  inputs: AgentInput[];
  messages?: Message[];
  hasOlderMessages?: boolean;
  following: boolean;
  latest: () => void;
  composerRef?: Ref<HTMLFormElement>;
  autoFocus: boolean;
  persistDraft?: boolean;
  shortChat?: boolean;
  initialChatModel?: ModelSelection;
  onShortChatStarted?: (id: string) => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const user = useSessionUser();
  const action = useAction();
  const draftKey = persistDraft ? `prompt:${agentId}` : null;
  const [prompt, setPrompt] = useDraft(draftKey);
  const history = useComposerHistory({
    agentId,
    inputs,
    messages,
    hasOlderMessages,
    setPrompt,
  });
  const editPrompt = (text: string) => {
    history.cancelPending();
    setPrompt(text);
  };
  const attachments = useComposerAttachments(
    agentId,
    draftKey ? `zentrale:draft-files:${user?.id ?? ""}:${draftKey}` : null,
  );
  const picker = useRef<HTMLInputElement>(null);
  const sending = useRef(false);
  const createdChatId = useRef("");
  const mounted = useRef(true);
  const [sideQuestion, setSideQuestion] = useState<string | null>(null);

  useEffect(() => {
    setSideQuestion(null);
  }, [agentId]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const hasMessage = Boolean(prompt.trim() || attachments.items.length);
  const send = async (mode: "steer" | "queue" = "steer", text = prompt) => {
    if (
      (!text.trim() && !attachments.items.length) ||
      attachments.restoring ||
      attachments.uploading ||
      sending.current ||
      action.busy
    )
      return;

    sending.current = true;
    try {
      const parsed = shortChat ? null : composerCommand(text);
      if (parsed) {
        let handled = true;
        await action.run(async () => {
          handled = await parsed.command.execute(
            {
              side: setSideQuestion,
              resume: () =>
                api.mutate(
                  "mutation($agentId:String!){resumeInputs(agentId:$agentId)}",
                  { agentId },
                  { announce: false },
                ),
              stop: () =>
                api.mutate(
                  "mutation($agentId:String!){stopAgent(agentId:$agentId)}",
                  { agentId },
                  { announce: false },
                ),
            },
            parsed.args,
          );

          if (handled) {
            history.reset();
            setPrompt("");
          }
        });

        if (handled) return;
      }

      let targetId = agentId;
      if (onShortChatStarted) {
        if (!createdChatId.current) {
          await action.run(
            async () => {
              const result = await api.mutate<{
                createShortChat: { id: string };
              }>(
                "mutation($choice:ModelChoiceInput){createShortChat(choice:$choice){id}}",
                { choice: initialChatModel },
                { announce: false },
              );
              createdChatId.current = result.createShortChat.id;
            },
            "create",
            { announce: false },
          );
        }

        if (!createdChatId.current || !mounted.current) return;
        targetId = createdChatId.current;
      }

      const uploaded = await attachments.upload(targetId);
      if (!uploaded || !mounted.current) return;

      api.inputs.submit(targetId, text, mode, uploaded);
      history.reset();
      setPrompt("");
      attachments.clear();
      latest();
      onShortChatStarted?.(targetId);
    } finally {
      sending.current = false;
    }
  };

  const renderInput = (commandsOpen = false) => (
    <ChatInput
      value={prompt}
      onChange={editPrompt}
      autoFocus={autoFocus}
      compact
      isDisabled={attachments.uploading || (shortChat && action.busy)}
      isReadOnly={!shortChat && action.busy}
      label={t(shortChat ? "Nachricht" : "Aufgabe oder neue Instruktion")}
      placeholder={t("Schreib eine Nachricht …")}
      onPaste={attachments.paste}
      onKeyDown={(event) => {
        if (
          event.nativeEvent.isComposing ||
          (commandsOpen &&
            ["ArrowDown", "ArrowUp", "Enter", "Tab", "Escape"].includes(
              event.key,
            ))
        )
          return;

        if (event.key === "ArrowUp" || event.key === "ArrowDown") {
          history.navigate(event);
        } else if (event.key === "Enter" && !event.shiftKey) {
          event.preventDefault();
          if (hasMessage) void send();
        } else if (
          !shortChat &&
          event.key === "Tab" &&
          !event.shiftKey &&
          !event.ctrlKey &&
          !event.metaKey &&
          !event.altKey &&
          hasMessage
        ) {
          event.preventDefault();
          void send("queue");
        }
      }}
    />
  );

  return (
    <>
      <form
        ref={composerRef}
        onDrop={attachments.drop}
        onDragEnter={attachments.dragEnter}
        onDragLeave={attachments.dragLeave}
        onDragOver={attachments.dragOver}
        className="fixed right-[var(--side-drawer-width,0px)] bottom-0 left-0 z-20 bg-surface px-4 pt-2 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:px-6 lg:left-[var(--sidebar-width,260px)] lg:px-8"
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <div className="relative mx-auto max-w-5xl">
          <Failure message={action.error} />
          <Failure message={t(attachments.error)} />
          {(attachments.restoring || attachments.saving) && (
            <p role="status" className="mb-2 text-sm text-muted">
              {t(
                attachments.restoring
                  ? "Anhänge werden geladen …"
                  : "Anhänge werden gespeichert …",
              )}
            </p>
          )}
          {attachments.dragging && (
            <p
              role="status"
              className="mb-3 rounded-lg border-2 border-dashed border-accent bg-accent-soft p-3 text-center text-sm"
            >
              {t("Dateien hier ablegen")}
            </p>
          )}
          {attachments.items.length > 0 && (
            <ul
              aria-label={t("Anhänge")}
              className="mb-3 flex max-h-32 flex-wrap gap-2 overflow-y-auto"
            >
              {attachments.items.map((item) => {
                const name = item.file ? item.file.name : item.uploaded.name;
                const size = item.file ? item.file.size : item.uploaded.size;
                return (
                  <li
                    key={item.id}
                    className="relative flex min-w-0 max-w-56 items-center gap-2 rounded-lg border border-border bg-surface-secondary py-2 pr-9 pl-2"
                  >
                    {item.preview ? (
                      <img
                        src={item.preview}
                        alt={name}
                        className="size-14 shrink-0 rounded object-cover"
                      />
                    ) : (
                      <Icon name="file" className="size-7" />
                    )}
                    <span className="min-w-0">
                      <span className="block truncate text-xs" title={name}>
                        {name}
                      </span>
                      <span className="text-[11px] text-muted">
                        {Math.ceil(size / 1024)} KiB
                      </span>
                    </span>
                    <Button
                      isIconOnly
                      size="sm"
                      variant="ghost"
                      className="absolute top-0 right-0 min-h-8 min-w-8"
                      aria-label={t("Anhang entfernen: {name}", {
                        name,
                      })}
                      isDisabled={
                        attachments.restoring || attachments.uploading
                      }
                      onPress={() => attachments.remove(item.id)}
                    >
                      <Icon name="error" className="size-3.5" />
                    </Button>
                  </li>
                );
              })}
            </ul>
          )}
          {attachments.uploading && (
            <div className="mb-2 flex items-center justify-between gap-3 text-xs">
              <p role="status">
                {t("Anhänge werden hochgeladen …")} {attachments.progress}/
                {attachments.items.length}
              </p>
              <Button variant="ghost" size="sm" onPress={attachments.cancel}>
                {t("Upload abbrechen")}
              </Button>
            </div>
          )}
          <input
            ref={picker}
            type="file"
            multiple
            className="hidden"
            aria-label={t("Dateien auswählen")}
            onChange={(event) => {
              attachments.add(Array.from(event.target.files ?? []));
              event.target.value = "";
            }}
          />
          {!onShortChatStarted && (
            <AgentInbox
              agentId={agentId}
              inputs={inputs}
              onEdit={(text, files = []) => {
                editPrompt(prompt ? prompt + "\n" + text : text);
                attachments.restore(files);
              }}
            />
          )}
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
          <div className="flex items-end gap-1 rounded-2xl border border-border bg-surface-secondary p-1.5 focus-within:border-accent">
            <Button
              isIconOnly
              variant="ghost"
              className="min-h-11 min-w-11 shrink-0"
              aria-label={t("Dateien anhängen")}
              isDisabled={
                attachments.restoring || attachments.uploading || action.busy
              }
              onPress={() => picker.current?.click()}
            >
              <Icon name="attachment" />
            </Button>
            {shortChat ? (
              renderInput()
            ) : (
              <ComposerCommandMenu
                value={prompt}
                onChange={editPrompt}
                onCommand={(name) => void send("steer", `/${name}`)}
              >
                {renderInput}
              </ComposerCommandMenu>
            )}
            <Button
              isIconOnly
              type="submit"
              aria-label={t("Nachricht senden")}
              isDisabled={
                !hasMessage || attachments.restoring || attachments.uploading
              }
              isPending={action.busy}
              className="min-h-11 min-w-11 shrink-0 rounded-xl"
            >
              <Icon name="send" />
            </Button>
          </div>
        </div>
      </form>
      {!shortChat && sideQuestion !== null && (
        <SideConversation
          agentId={agentId}
          initialQuestion={sideQuestion}
          onClose={() => setSideQuestion(null)}
        />
      )}
    </>
  );
});
