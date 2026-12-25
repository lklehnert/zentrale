import { useComposer } from "./composer";
import { loadRust } from "./rust";
import { Button } from "@heroui/react";
import { useEffect, useRef, useState } from "react";
import { ChatHeader } from "./chat-header";
import {
  ChatInput,
  ChatInputBar,
  ChatAttachmentPicker,
  ChatComposer,
} from "./chat-input";
import {
  ChatPage,
  ChatTranscript,
  ChatEntry,
  UserBubble,
  UserText,
} from "./chat-layout";

import { ToolActivityEntry } from "./agent-conversation";
import { FileCard } from "./attachment-list";
import { WorkingIndicator } from "./working-indicator";
import { useTranscriptViewport } from "./transcript-viewport";
import type { ToolActivity } from "./generated";
import { MessageMarkdown } from "./message-markdown";
import { useI18n } from "./preferences";
import { Failure } from "./ui";

type Info = { model: string; search: string; vm: boolean };
type Entry =
  | {
      type: "user";
      id: string;
      text: string;
      file?: Pick<File, "name" | "size">;
      status: "pending" | "accepted" | "rejected";
    }
  | { type: "assistant"; text: string; streaming: boolean }
  | { type: "file"; id: string; file: Pick<File, "name" | "size"> }
  | { type: "tool"; id: string; activity: ToolActivity };

type View = Info & {
  busy: boolean;
  stopping: boolean;
  retrying: boolean;
  reading: boolean;
  sent: boolean;
  error: string;
} & ({ messages: Entry[] } | { index: number; item: Entry });

type PrivateSession = {
  submit(text: string, file?: File): void;
  cancel(): void;
  save(id: string, name: string): void;
  free(): void;
};

export function PrivateChat({ close }: { close: () => void }) {
  const { t } = useI18n();
  const [info, setInfo] = useState<View>();
  const [error, setError] = useState("");
  const [messages, setMessages] = useState<Entry[]>([]);
  const {
    prompt: text,
    edit: setText,
    navigate,
  } = useComposer(undefined, "", () => [
    messages.flatMap((m) => (m.type === "user" ? [[m.id, m.text]] : [])),
    [],
    false,
  ]);
  const [file, setFile] = useState<File>();
  const viewport = useTranscriptViewport(false);
  const session = useRef<PrivateSession | null>(null);
  const {
    busy = false,
    stopping = false,
    retrying = false,
    reading: sending = false,
  } = info ?? {};
  useEffect(() => {
    let disposed = false;
    const update = (raw: string | null, problem?: string) => {
      if (disposed) return;
      if (!raw) {
        if (problem) setError(problem);
        else close();
        return;
      }
      const frame: View = JSON.parse(raw);
      setInfo(frame);
      if (frame.sent) {
        setText("");
        setFile(undefined);
        setError("");
        viewport.latest();
      }
      if (frame.error) setError(frame.error);
      if ("messages" in frame) setMessages(frame.messages);
      else
        setMessages((previous) => {
          const next = previous.slice();
          next[frame.index] = frame.item;
          return next;
        });
    };
    const start = async () => {
      const rust = await loadRust();
      if (disposed) return;
      const preview =
        (
          globalThis as typeof globalThis & {
            __ZENTRALE_PREVIEW_BASE__?: string;
          }
        ).__ZENTRALE_PREVIEW_BASE__ ?? "/";
      session.current = rust.Ephemeral.open(
        preview.replace(/\/?$/, "/") + "private-chat",
        update,
      );
    };
    void start().catch(() => {
      if (!disposed) setError("Der private Chat ist derzeit nicht verfügbar.");
    });
    return () => {
      disposed = true;
      session.current?.free();
      session.current = null;
    };
  }, [close]);
  useEffect(() => {
    if (info && !sending && !stopping)
      viewport.composer.current?.querySelector("textarea")?.focus();
  }, [Boolean(info), sending, stopping, viewport.composer]);
  function send() {
    try {
      session.current?.submit(text, file);
    } catch (error) {
      setError(
        typeof error === "string"
          ? error
          : "Die Nachricht konnte nicht gesendet werden.",
      );
    }
  }
  function cancel() {
    session.current?.cancel();
  }
  const disabled = !info?.model || !!sending || !!stopping;
  return (
    <ChatPage ref={viewport.root} aria-label={t("Privater Chat")}>
      <ChatHeader
        title={
          <div className="min-w-0">
            <h1 className="truncate text-lg font-medium">
              {t("Privater Chat")}
            </h1>
            {info && (
              <p className="truncate text-xs text-muted">
                {info.model} · {t("Suche")}{" "}
                {info.search === "off" ? t("Deaktiviert") : info.search}
              </p>
            )}
          </div>
        }
        status={busy ? "running" : undefined}
        onStop={busy ? cancel : undefined}
        busy={stopping}
      >
        <Button variant="secondary" onPress={close}>
          {t("Jetzt löschen")}
        </Button>
      </ChatHeader>
      <ChatTranscript>
        <p className="mb-5 text-sm leading-6 text-muted">
          {t(
            "Verlauf nur im RAM. Beim Schließen, bei Verbindungsverlust oder nach 30 Minuten ohne Aktivität wird alles verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten.",
          )}{" "}
          {info?.vm && t("Code läuft in einer eigenen temporären lokalen VM.")}
        </p>
        <ol
          className="min-w-0"
          aria-label={t("Nachrichten und Werkzeugaktivität")}
        >
          {messages.map((m, i) => {
            switch (m.type) {
              case "tool":
                return (
                  <ToolActivityEntry key={i} id={m.id} activity={m.activity} />
                );
              case "user":
                return (
                  <ChatEntry key={i} role="user">
                    <UserBubble>
                      <UserText content={m.text} />
                      {m.file && (
                        <ul className="mt-3">
                          <FileCard id={m.id} {...m.file} />
                        </ul>
                      )}
                      {m.status === "pending" && (
                        <p role="status" className="text-xs text-muted">
                          {t("Wird gesendet …")}
                        </p>
                      )}
                      {m.status === "rejected" && (
                        <p role="alert" className="text-sm text-danger">
                          {t("Die Nachricht konnte nicht gesendet werden.")}
                        </p>
                      )}
                    </UserBubble>
                  </ChatEntry>
                );
              case "assistant":
                return (
                  <ChatEntry key={i} role="assistant">
                    <MessageMarkdown
                      content={m.text}
                      renderMath
                      preview={m.streaming}
                    />
                  </ChatEntry>
                );
              case "file":
                return (
                  <FileCard
                    key={i}
                    id={m.id}
                    {...m.file}
                    save={() => session.current?.save(m.id, m.file.name)}
                  />
                );
            }
          })}
        </ol>
        {busy && (
          <WorkingIndicator
            label={
              retrying
                ? t("Unterbrochen, neuer Versuch folgt automatisch …")
                : undefined
            }
          />
        )}
      </ChatTranscript>
      <ChatComposer
        ref={viewport.composer}
        following={viewport.following}
        latest={viewport.latest}
        autoComplete="off"
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <Failure message={error ? t(error) : ""} />
        {file && (
          <ul className="mb-2">
            <FileCard
              id="draft"
              name={file.name}
              size={file.size}
              draft={{ onRemove: () => setFile(undefined), disabled }}
            />
          </ul>
        )}
        <ChatInputBar
          sendLabel={t("Nachricht senden")}
          isSending={sending}
          isSendDisabled={disabled || !text.trim()}
        >
          {info?.vm && (
            <ChatAttachmentPicker
              disabled={disabled}
              add={(files) => {
                setFile(files[0]);
              }}
            />
          )}
          <ChatInput
            label={t("Private Nachricht")}
            value={text}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            isDisabled={disabled}
            onChange={setText}
            onKeyDown={navigate}
            onSend={() => void send()}
          />
        </ChatInputBar>
      </ChatComposer>
    </ChatPage>
  );
}
