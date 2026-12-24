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
import { toolOutcome } from "./agent-activity";
import { ToolActivityEntry } from "./agent-conversation";
import { FileCard } from "./attachment-list";
import { WorkingIndicator } from "./working-indicator";
import { useTranscriptViewport } from "./transcript-viewport";
import type { ToolActivity } from "./generated";
import { MessageMarkdown } from "./message-markdown";
import { useI18n } from "./preferences";
import { Failure } from "./ui";

const idle = 30 * 60 * 1000;
type ChatFile = { name: string; data: string };
type Info = { model: string; search: string; vm: boolean };
type Entry =
  | {
      type: "user";
      id: string;
      text: string;
      file?: Pick<File, "name" | "size">;
      status: "pending" | "accepted" | "rejected";
    }
  | { type: "assistant"; id: string; text: string; final: boolean }
  | { type: "file"; file: ChatFile }
  | { type: "tool"; id: string; activity: ToolActivity }
  | { type: "error" };
type Update =
  | { type: "retry" | "resuming" }
  | ({ type: "ready" } & Info)
  | { type: "accepted" | "rejected"; id: string; more?: boolean }
  | { type: "message" | "delta"; id: string; text: string }
  | { type: "done"; text: string; more?: boolean }
  | { type: "error" }
  | { type: "file"; file: ChatFile }
  | { type: "tool"; id: string; activity: ToolActivity };

function upsert(entries: Entry[], index: number, item: Entry): Entry[] {
  const next = entries.slice();
  next[index < 0 ? entries.length : index] = item;
  return next;
}

function updateEntries(entries: Entry[], update: Update): Entry[] {
  switch (update.type) {
    case "retry":
      return entries.filter((item) => item.type !== "assistant" || item.final);
    case "accepted":
    case "rejected":
      return entries.map((item) =>
        item.type === "user" && item.id === update.id
          ? { ...item, status: update.type }
          : item,
      );
    case "delta":
    case "message": {
      const id = update.id ?? "";
      const index = entries.findIndex(
        (item) => item.type === "assistant" && item.id === id && !item.final,
      );
      const previous = entries[index];
      const text =
        update.type === "delta" && previous?.type === "assistant"
          ? previous.text + update.text
          : update.text;
      const item: Entry = {
        type: "assistant",
        id,
        text,
        final: update.type === "message",
      };
      return upsert(entries, index, item);
    }
    case "tool": {
      const index = entries.findIndex(
        (item) => item.type === "tool" && item.id === update.id,
      );
      return upsert(entries, index, update);
    }
    case "file":
      return [...entries, update];
    case "error":
      return [
        ...entries.map((item): Entry => {
          if (item.type === "user" && item.status === "pending")
            return { ...item, status: "rejected" };
          if (
            item.type === "tool" &&
            toolOutcome(item.activity.content).status === "running"
          )
            return {
              ...item,
              activity: {
                ...item.activity,
                content: JSON.stringify({ error: "Abgebrochen" }),
              },
            };
          return item;
        }),
        update,
      ];
    case "done": {
      // An input or a file can arrive after the final item. Older servers
      // only sent deltas and the complete text on done.
      let index = entries.length - 1;
      while (index >= 0 && entries[index].type !== "assistant") index--;
      const last = entries[index];
      if (last?.type === "assistant" && last.final && last.text === update.text)
        return entries;
      const final: Entry = {
        type: "assistant",
        id: "",
        text: update.text,
        final: true,
      };
      return last?.type === "assistant" && !last.final
        ? upsert(entries, index, final)
        : [...entries, final];
    }
    default:
      return entries;
  }
}

// Files stay as in-memory WebSocket payloads until the user chooses to save.
function download(file: ChatFile) {
  const data = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0));
  const link = document.createElement("a");
  link.download = file.name;
  link.href = URL.createObjectURL(
    new Blob([data], { type: "application/octet-stream" }),
  );
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

export function PrivateChat({ close }: { close: () => void }) {
  const { t } = useI18n();
  const [info, setInfo] = useState<Info>();
  const [error, setError] = useState("");
  const [messages, setMessages] = useState<Entry[]>([]);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const [file, setFile] = useState<File>();
  const viewport = useTranscriptViewport(false, true);
  const sequence = useRef(0);
  const reading = useRef<FileReader | null>(null);
  const [sending, setSending] = useState(false);
  const [stopping, setStopping] = useState(false);
  const socket = useRef<WebSocket | null>(null);
  const lastActivity = useRef(Date.now());
  const lastSent = useRef(0);
  useEffect(() => {
    const preview =
      (globalThis as typeof globalThis & { __ZENTRALE_PREVIEW_BASE__?: string })
        .__ZENTRALE_PREVIEW_BASE__ ?? "/";
    const url = new URL(
      `${preview.replace(/\/?$/, "/")}private-chat`,
      location.origin,
    );
    url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(url);
    socket.current = ws;
    let ready = false;
    ws.onmessage = (event) => {
      const message: Update = JSON.parse(event.data);
      if (message.type === "ready") {
        ready = true;
        setInfo(message);
        return;
      }
      setRetrying(message.type === "retry");
      setMessages((entries) => updateEntries(entries, message));
      if (message.type === "accepted") setBusy(true);
      if (message.type === "rejected") setBusy(Boolean(message.more));
      if (message.type === "done" || message.type === "error") {
        setBusy(message.type === "done" && Boolean(message.more));
        setStopping(false);
      }
    };
    ws.onclose = (event) => {
      if (ready) {
        close();
        return;
      }
      setError(
        event.reason === "vpn"
          ? "Private Chats benötigen eine aktive VPN-Verbindung."
          : event.reason === "unconfigured"
            ? "Für private Chats muss die Administration zuerst ein Standardmodell auswählen."
            : "Der private Chat ist derzeit nicht verfügbar.",
      );
    };
    let timer: number;
    function expire() {
      clearTimeout(timer);
      const remaining = idle - (Date.now() - lastActivity.current);
      if (remaining <= 0) {
        ws.close();
        close();
      } else timer = window.setTimeout(expire, remaining);
    }
    function discard() {
      ws.close();
      close();
    }
    expire();
    window.addEventListener("pagehide", discard);
    document.addEventListener("visibilitychange", expire);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("pagehide", discard);
      document.removeEventListener("visibilitychange", expire);
      reading.current?.abort();
      ws.onclose = null;
      ws.onmessage = null;
      ws.close();
      socket.current = null;
    };
  }, [close]);
  useEffect(() => {
    if (info && !sending && !stopping)
      viewport.composer.current?.querySelector("textarea")?.focus();
  }, [info, sending, stopping, viewport.composer]);
  function activity() {
    const now = Date.now();
    if (now - lastActivity.current >= idle) {
      close();
      return;
    }
    lastActivity.current = now;
    if (
      socket.current?.readyState === WebSocket.OPEN &&
      now - lastSent.current >= 1000
    ) {
      socket.current.send(JSON.stringify({ type: "activity" }));
      lastSent.current = now;
    }
  }
  async function send() {
    const ws = socket.current;
    if (
      !info ||
      !text.trim() ||
      sending ||
      stopping ||
      reading.current ||
      ws?.readyState !== WebSocket.OPEN
    )
      return;
    if (
      new TextEncoder().encode(text).length > 64000 ||
      (file && file.size > 25 * 1024 * 1024)
    ) {
      setError("Maximal 64.000 Byte Text und 25 MiB pro Datei.");
      return;
    }
    setSending(true);
    setError("");
    try {
      let attachment: ChatFile | undefined;
      if (file) {
        const reader = new FileReader();
        reading.current = reader;
        const data = await new Promise<string>((resolve, reject) => {
          reader.onload = () => resolve(String(reader.result).split(",")[1]);
          reader.onerror = reject;
          reader.onabort = () => resolve("");
          reader.readAsDataURL(file);
        });
        if (reader.result === null) return;
        attachment = { name: file.name, data };
      }
      if (ws !== socket.current || ws.readyState !== WebSocket.OPEN) return;
      const id = String(++sequence.current);
      ws.send(
        JSON.stringify({
          type: busy ? "steer" : "question",
          id,
          text,
          file: attachment,
        }),
      );
      setMessages((prev) => [
        ...prev,
        {
          type: "user",
          id,
          text,
          status: "pending",
          file: file && { name: file.name, size: file.size },
        },
      ]);
      setBusy(true);
      setText("");
      setFile(undefined);
      viewport.latest();
    } catch {
      if (ws === socket.current)
        setError("Die Nachricht konnte nicht gesendet werden.");
    } finally {
      reading.current = null;
      setSending(false);
    }
  }

  function cancel() {
    if (socket.current?.readyState !== WebSocket.OPEN) return;
    setStopping(true);
    reading.current?.abort();
    socket.current.send(JSON.stringify({ type: "cancel" }));
  }

  const disabled = !info || sending || stopping;
  return (
    <ChatPage
      ref={viewport.root}
      aria-label={t("Privater Kurzchat")}
      onPointerDown={activity}
      onKeyDown={activity}
      onWheel={activity}
      onTouchMove={activity}
    >
      <ChatHeader
        title={
          <div className="min-w-0">
            <h1 className="truncate text-lg font-medium">
              {t("Privater Kurzchat")}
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
                    <MessageMarkdown content={m.text} renderMath />
                  </ChatEntry>
                );
              case "file":
                return (
                  <FileCard
                    key={i}
                    id={String(i)}
                    name={m.file.name}
                    size={Math.floor(
                      (m.file.data.replace(/=+$/, "").length * 3) / 4,
                    )}
                    save={() => download(m.file)}
                  />
                );
              case "error":
                return (
                  <li key={i} role="alert" className="text-sm text-danger">
                    {t("Antwort abgebrochen oder nicht verfügbar.")}
                  </li>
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
                activity();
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
            onChange={(value) => {
              activity();
              setText(value);
            }}
            onSend={() => void send()}
          />
        </ChatInputBar>
      </ChatComposer>
    </ChatPage>
  );
}
