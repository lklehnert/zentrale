import { Button } from "@heroui/react";
import { memo, useEffect, useRef, useState, type Ref } from "react";
import { useAPI } from "./api";
import type { AgentInput, Message } from "./generated";
import type { ModelSelection } from "./model-selection";
import { useI18n } from "./preferences";
import { Failure, useAction } from "./ui";
import { AttachmentList } from "./attachment-list";
import { AgentInbox } from "./agent-inbox";
import {
  ChatComposer,
  ChatAttachmentPicker,
  ChatInput,
  ChatInputBar,
} from "./chat-input";
import { useComposerAttachments } from "./composer-attachments";
import { SideConversation } from "./side-conversation";
import { composerCommand } from "./composer-commands";
import { ComposerCommandMenu } from "./composer-command-menu";
import { useComposer } from "./composer";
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
  const { prompt, edit, navigate } = useComposer(
    persistDraft ? user?.id : undefined,
    agentId,
    () => [
      (messages ?? [])
        .filter((m) => m.role === "user")
        .map((m) => [m.id, m.content]),
      [...inputs, ...api.inputs.forAgent(agentId)].map((i) => [i.id, i.text]),
      !!hasOlderMessages,
    ],
  );
  const attachments = useComposerAttachments(
    agentId,
    draftKey && user?.id ? `zentrale:draft-files:${user.id}:${draftKey}` : null,
  );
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
      const parsed = onShortChatStarted ? null : composerCommand(text);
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
            edit("");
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
                createConversation: { id: string };
              }>(
                "mutation($choice:ModelChoiceInput){createConversation(choice:$choice){id}}",
                { choice: initialChatModel },
                { announce: false },
              );
              createdChatId.current = result.createConversation.id;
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

      await action.run(
        async () => {
          if (
            !(await api.inputs.submit(targetId, text, mode, uploaded)) ||
            !mounted.current
          )
            return;
          edit("");
          attachments.clear();
          latest();
          onShortChatStarted?.(targetId);
        },
        "enqueue",
        { announce: false },
      );
    } finally {
      sending.current = false;
    }
  };

  const renderInput = (commandsOpen = false) => (
    <ChatInput
      value={prompt}
      onChange={edit}
      autoFocus={autoFocus}
      isDisabled={attachments.uploading || (shortChat && action.busy)}
      isReadOnly={!shortChat && action.busy}
      label={t(shortChat ? "Nachricht" : "Aufgabe oder neue Instruktion")}
      onPaste={attachments.paste}
      onSend={
        commandsOpen
          ? undefined
          : () => {
              if (hasMessage) void send();
            }
      }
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
          navigate(event);
        } else if (
          !onShortChatStarted &&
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
      <ChatComposer
        following={following}
        latest={latest}
        ref={composerRef}
        onDrop={attachments.drop}
        onDragEnter={attachments.dragEnter}
        onDragLeave={attachments.dragLeave}
        onDragOver={attachments.dragOver}
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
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
        <AttachmentList
          agentId={agentId}
          attachments={attachments.items}
          draft={{
            disabled: attachments.restoring || attachments.uploading,
            onRemove: attachments.remove,
            progress: attachments.uploading ? attachments.progress : undefined,
          }}
        />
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
        {!onShortChatStarted && (
          <AgentInbox
            agentId={agentId}
            inputs={inputs}
            onEdit={(text, files = []) => {
              edit(prompt ? prompt + "\n" + text : text);
              attachments.restore(files);
            }}
          />
        )}
        <ChatInputBar
          sendLabel={t("Nachricht senden")}
          isSendDisabled={
            !hasMessage || attachments.restoring || attachments.uploading
          }
          isSending={action.busy}
        >
          <ChatAttachmentPicker
            multiple
            add={attachments.add}
            disabled={
              attachments.restoring || attachments.uploading || action.busy
            }
          />
          {onShortChatStarted ? (
            renderInput()
          ) : (
            <ComposerCommandMenu
              value={prompt}
              onChange={edit}
              onCommand={(name) => void send("steer", `/${name}`)}
            >
              {renderInput}
            </ComposerCommandMenu>
          )}
        </ChatInputBar>
      </ChatComposer>
      {sideQuestion !== null && (
        <SideConversation
          agentId={agentId}
          initialQuestion={sideQuestion}
          onClose={() => setSideQuestion(null)}
        />
      )}
    </>
  );
});
