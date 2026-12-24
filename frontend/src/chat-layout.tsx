import type { ComponentProps, ReactNode } from "react";
import { useI18n } from "./preferences";

// Presentation only. Callers own subscriptions, navigation and storage.
export function ChatPage(props: ComponentProps<"section">) {
  return (
    <section
      {...props}
      className="min-w-0 [&_*]:scroll-mb-[var(--composer-space,12rem)] [&_*]:scroll-mt-17"
    />
  );
}

export function ChatTranscript({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  return (
    <div
      role="region"
      aria-label={t("Agentenverlauf")}
      className="mx-auto min-w-0 max-w-[96rem] py-6 sm:py-8"
    >
      {children}
    </div>
  );
}

export function ChatEntry({
  role,
  id,
  time,
  compact,
  children,
}: {
  role: string;
  id?: string;
  time?: ReactNode;
  compact?: boolean;
  children: ReactNode;
}) {
  const { t } = useI18n();
  const user = role === "user";
  return (
    <li
      data-message-id={id}
      className={
        user
          ? "my-6 ml-auto w-fit min-w-0 max-w-[90%] first:mt-0"
          : compact
            ? "min-w-0 py-0.5"
            : "min-w-0 py-5"
      }
    >
      <div className="sr-only">
        {role !== "event" && <span>{t(user ? "Du" : "Agent")}</span>}
        {time}
      </div>
      {children}
    </li>
  );
}

export function UserBubble({ children }: { children: ReactNode }) {
  return (
    <div
      data-slot="user-message-bubble"
      className="ml-auto w-fit max-w-full rounded-3xl bg-surface-secondary px-5 py-3"
    >
      {children}
    </div>
  );
}

export function UserText({ content }: { content: string }) {
  return content ? (
    <p className="whitespace-pre-wrap break-words leading-7 [overflow-wrap:anywhere]">
      {content}
    </p>
  ) : null;
}
