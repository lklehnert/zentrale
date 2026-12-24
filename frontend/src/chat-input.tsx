import { Button, Label, TextArea, TextField } from "@heroui/react";
import { useRef, type ComponentProps, type ReactNode } from "react";

import { Icon } from "./icons";
import { useI18n } from "./preferences";

export function ChatComposer({
  following,
  latest,
  children,
  ...form
}: ComponentProps<"form"> & {
  following: boolean;
  latest: () => void;
}) {
  const { t } = useI18n();
  return (
    <form
      {...form}
      data-chat-composer
      className="fixed right-[var(--side-drawer-width,0px)] bottom-0 left-0 z-20 bg-surface px-4 pt-2 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:px-6 lg:left-[var(--sidebar-width,260px)] lg:px-8"
    >
      <div className="relative mx-auto max-w-5xl">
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
        {children}
      </div>
    </form>
  );
}

export function ChatAttachmentPicker({
  disabled,
  multiple = false,
  add,
}: {
  disabled: boolean;
  multiple?: boolean;
  add: (files: File[]) => void;
}) {
  const { t } = useI18n();
  const picker = useRef<HTMLInputElement>(null);
  return (
    <>
      <input
        ref={picker}
        type="file"
        multiple={multiple}
        className="hidden"
        aria-label={t("Dateien auswählen")}
        disabled={disabled}
        onChange={(event) => {
          add(Array.from(event.target.files ?? []));
          event.target.value = "";
        }}
      />
      <Button
        isIconOnly
        variant="ghost"
        className="min-h-11 min-w-11 shrink-0"
        aria-label={t(multiple ? "Dateien anhängen" : "Datei anhängen")}
        isDisabled={disabled}
        onPress={() => picker.current?.click()}
      >
        <Icon name="attachment" />
      </Button>
    </>
  );
}

export function ChatInputBar({
  children,
  sendLabel,
  isSendDisabled,
  isSending,
}: {
  children: ReactNode;
  sendLabel: string;
  isSendDisabled: boolean;
  isSending?: boolean;
}) {
  return (
    <div className="flex items-end gap-1 rounded-2xl border border-border bg-surface-secondary p-1.5 focus-within:border-accent">
      {children}
      <Button
        isIconOnly
        type="submit"
        aria-label={sendLabel}
        isDisabled={isSendDisabled}
        isPending={isSending}
        className="min-h-11 min-w-11 shrink-0 rounded-xl"
      >
        <Icon name="send" />
      </Button>
    </div>
  );
}

export function ChatInput({
  label,
  value,
  onChange,
  autoFocus,
  isDisabled,
  isReadOnly,
  onSend,
  onKeyDown,
  ...input
}: Pick<
  ComponentProps<typeof TextField>,
  "value" | "onChange" | "autoFocus" | "isDisabled" | "isReadOnly"
> &
  Pick<
    ComponentProps<typeof TextArea>,
    "onPaste" | "onKeyDown" | "autoCorrect" | "autoComplete" | "spellCheck"
  > & {
    label: string;
    onSend?: () => void;
  }) {
  const { t } = useI18n();
  return (
    <TextField
      fullWidth
      className="min-w-0 flex-1"
      value={value}
      onChange={onChange}
      autoFocus={autoFocus}
      isDisabled={isDisabled}
      isReadOnly={isReadOnly}
    >
      <Label className="sr-only">{label}</Label>
      <TextArea
        className="min-h-11 max-h-40 resize-none border-0 bg-transparent px-1 py-3 outline-none [field-sizing:content]"
        style={{ boxShadow: "none" }}
        rows={1}
        placeholder={t("Schreib eine Nachricht …")}
        {...input}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) return;
          onKeyDown?.(event);
          if (
            onSend &&
            !event.defaultPrevented &&
            event.key === "Enter" &&
            !event.shiftKey
          ) {
            event.preventDefault();
            onSend();
          }
        }}
      />
    </TextField>
  );
}
