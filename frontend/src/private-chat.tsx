import { Button } from "@heroui/react";
import { useEffect, useRef, useState } from "react";
import { FullscreenDialog, FullscreenDialogHeader } from "./fullscreen-dialog";
import { MessageMarkdown } from "./message-markdown";
import { useI18n } from "./preferences";
import { Failure } from "./ui";

const idle = 30 * 60 * 1000;
type ChatFile = { name: string; data: string };
type Exchange = {
  question: string;
  answer: string;
  files: ChatFile[];
  failed?: boolean;
};
type Info = { model: string; search: string; vm: boolean };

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
  const [messages, setMessages] = useState<Exchange[]>([]);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [file, setFile] = useState<File>();
  const upload = useRef<HTMLInputElement>(null);
  const socket = useRef<WebSocket | null>(null);
  const bottom = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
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
      const message = JSON.parse(event.data);
      if (message.type === "ready") {
        ready = true;
        setInfo(message);
        return;
      }
      setMessages((previous) => {
        const current = previous.at(-1);
        if (!current) return previous;
        const next = { ...current };
        switch (message.type) {
          case "delta":
            next.answer += message.text;
            break;
          case "done":
            next.answer = message.text;
            break;
          case "error":
            next.failed = true;
            break;
          case "file":
            next.files = [...next.files, message.file];
            break;
        }
        return [...previous.slice(0, -1), next];
      });
      if (message.type === "done" || message.type === "error") setBusy(false);
    };
    ws.onclose = (event) => {
      if (ready) {
        close();
        return;
      }
      setError(
        event.reason === "unconfigured"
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
      ws.onclose = null;
      ws.onmessage = null;
      ws.close();
      socket.current = null;
    };
  }, [close]);
  useEffect(() => {
    bottom.current?.scrollIntoView({ block: "nearest" });
  }, [messages]);
  useEffect(() => {
    if (info && !busy) input.current?.focus();
  }, [info, busy]);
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
    if (!info || !text.trim() || busy || ws?.readyState !== WebSocket.OPEN)
      return;
    if (
      new TextEncoder().encode(text).length > 64000 ||
      (file && file.size > 25 * 1024 * 1024)
    ) {
      setError("Maximal 64.000 Byte Text und 25 MiB pro Datei.");
      return;
    }
    setBusy(true);
    setError("");
    try {
      let attachment: ChatFile | undefined;
      if (file) {
        const reader = new FileReader();
        const data = await new Promise<string>((resolve, reject) => {
          reader.onload = () => resolve(String(reader.result).split(",")[1]);
          reader.onerror = reject;
          reader.readAsDataURL(file);
        });
        attachment = { name: file.name, data };
      }
      if (ws !== socket.current || ws.readyState !== WebSocket.OPEN) return;
      ws.send(JSON.stringify({ type: "question", text, file: attachment }));
      setMessages((prev) => [
        ...prev,
        {
          question: file ? `${text}\n📎 ${file.name}` : text,
          answer: "",
          files: [],
        },
      ]);
      setText("");
      setFile(undefined);
    } catch {
      setBusy(false);
      setError("Die Nachricht konnte nicht gesendet werden.");
    }
  }
  return (
    <FullscreenDialog onClose={close} keyboardDismissDisabled>
      <div
        className="flex min-h-0 flex-1 flex-col"
        onPointerDown={activity}
        onKeyDown={activity}
        onWheel={activity}
        onTouchMove={activity}
      >
        <FullscreenDialogHeader
          title={t("Privater Kurzchat")}
          subtitle={
            info
              ? `${info.model} · ${t("Suche")} ${info.search === "off" ? t("Deaktiviert") : info.search}`
              : undefined
          }
          onClose={close}
          actions={
            <Button variant="secondary" onPress={close}>
              {t("Jetzt löschen")}
            </Button>
          }
        />
        <div className="min-h-0 flex-1 overflow-y-auto">
          <div className="mx-auto max-w-3xl space-y-6 p-5">
            <p className="rounded-xl bg-surface p-4 text-sm leading-6 text-muted">
              {t(
                "Verlauf nur im RAM. Beim Schließen, bei Verbindungsverlust oder nach 30 Minuten ohne Aktivität wird alles verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten.",
              )}{" "}
              {info?.vm &&
                t("Code läuft in einer eigenen temporären lokalen VM.")}
            </p>
            <Failure message={error ? t(error) : ""} />
            {messages.map((m, i) => (
              <div key={i} className="space-y-4">
                <div className="ml-auto w-fit max-w-[90%] rounded-2xl bg-surface px-4 py-3 break-words whitespace-pre-wrap">
                  {m.question}
                </div>
                <MessageMarkdown content={m.answer} renderMath />
                {m.files.map((file, index) => (
                  <Button
                    key={index}
                    variant="secondary"
                    onPress={() => download(file)}
                  >
                    {file.name}
                  </Button>
                ))}
                {m.failed && (
                  <p role="alert" className="text-sm text-muted">
                    {t("Antwort abgebrochen oder nicht verfügbar.")}
                  </p>
                )}
              </div>
            ))}
            <div ref={bottom} />
          </div>
        </div>
        <div className="mx-auto w-full max-w-3xl space-y-2 p-4">
          {file && (
            <Button variant="secondary" onPress={() => setFile(undefined)}>
              {file.name} ×
            </Button>
          )}
          <textarea
            ref={input}
            value={text}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            disabled={!info || busy}
            rows={3}
            className="w-full resize-none rounded-2xl border border-border bg-surface p-3"
            placeholder={t("Private Nachricht")}
            aria-label={t("Private Nachricht")}
            onChange={(e) => {
              activity();
              setText(e.target.value);
            }}
            onKeyDown={(e) => {
              if (
                e.key === "Enter" &&
                !e.shiftKey &&
                !e.nativeEvent.isComposing
              ) {
                e.preventDefault();
                void send();
              }
            }}
          />
          <div className="flex justify-end gap-2">
            {info?.vm && (
              <>
                <input
                  hidden
                  type="file"
                  ref={upload}
                  onChange={(e) => {
                    activity();
                    setFile(e.currentTarget.files?.[0]);
                    e.currentTarget.value = "";
                  }}
                />
                <Button
                  isDisabled={busy}
                  variant="secondary"
                  onPress={() => upload.current?.click()}
                >
                  {t("Datei anhängen")}
                </Button>
              </>
            )}
            {busy ? (
              <Button
                variant="secondary"
                onPress={() =>
                  socket.current?.send(JSON.stringify({ type: "cancel" }))
                }
              >
                {t("Stoppen")}
              </Button>
            ) : (
              <Button isDisabled={!info || !text.trim()} onPress={send}>
                {t("Senden")}
              </Button>
            )}
          </div>
        </div>
      </div>
    </FullscreenDialog>
  );
}
