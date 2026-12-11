import { Button } from "@heroui/react";
import type { ReactNode } from "react";

import { statusLabels } from "./agent-format";
import { Icon } from "./icons";
import { useI18n } from "./preferences";
import { SidebarToggle } from "./shell";

export function ChatHeader({
  title,
  status,
  onStop,
  busy,
  children,
}: {
  title: ReactNode;
  status?: string;
  onStop?: () => void;
  busy?: boolean;
  children?: ReactNode;
}) {
  const { t } = useI18n();
  const label = status ? t(statusLabels[status] ?? status) : "";
  return (
    <header
      data-chat-header
      role="group"
      aria-label={t("Agentensteuerung")}
      className="fixed top-0 right-[var(--side-drawer-width,0px)] left-0 z-20 h-14 bg-surface px-4 sm:px-6 lg:left-[var(--sidebar-width)] lg:px-8"
    >
      <div className="flex h-full min-w-0 items-center gap-1 border-b border-border sm:gap-2">
        <SidebarToggle iconOnly />
        <div className="min-w-0 flex-1">{title}</div>
        {label && (
          <span
            role="status"
            title={label}
            className="flex shrink-0 items-center gap-1.5 text-xs text-muted"
          >
            <span
              aria-hidden="true"
              className={`size-2 rounded-full ${status === "running" ? "bg-accent" : status === "error" ? "bg-danger" : "bg-current"}`}
            />
            <span className="sr-only sm:not-sr-only">{label}</span>
          </span>
        )}
        {onStop && (
          <Button
            isIconOnly
            variant="ghost"
            className="min-h-11 min-w-11 shrink-0"
            aria-label={t("Stoppen")}
            isDisabled={busy}
            onPress={onStop}
          >
            <Icon name="stop" className="size-4" />
          </Button>
        )}
        {children}
      </div>
    </header>
  );
}
