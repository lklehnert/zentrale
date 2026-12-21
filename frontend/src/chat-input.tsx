import { Button, Label, TextArea, TextField } from "@heroui/react";
import type { ComponentProps, ReactNode } from "react";

import { Icon } from "./icons";
import { useI18n } from "./preferences";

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
  ...input
}: Pick<
  ComponentProps<typeof TextField>,
  "value" | "onChange" | "autoFocus" | "isDisabled" | "isReadOnly"
> &
  Pick<ComponentProps<typeof TextArea>, "onPaste" | "onKeyDown"> & {
    label: string;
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
      />
    </TextField>
  );
}
