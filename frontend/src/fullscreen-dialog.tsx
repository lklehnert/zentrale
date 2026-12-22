import {
  Button,
  Modal,
  Spinner,
  buttonVariants,
  type ButtonProps,
} from "@heroui/react";
import type { ComponentProps, ReactNode, Ref } from "react";

import { Icon } from "./icons";
import { useI18n } from "./preferences";

export const fullscreenDialogClass =
  "flex h-dvh max-h-dvh flex-col gap-0 overflow-hidden bg-background p-0 text-foreground";
export const fullscreenActionClass = "size-11 min-w-11 shrink-0";

export function FullscreenDialog({
  onClose,
  children,
  className = "",
  keyboardDismissDisabled,
}: {
  onClose: () => void;
  children: ReactNode;
  className?: string;
  keyboardDismissDisabled?: boolean;
}) {
  return (
    <Modal isOpen onOpenChange={(open) => !open && onClose()}>
      <Modal.Backdrop
        isDismissable={false}
        isKeyboardDismissDisabled={keyboardDismissDisabled}
      >
        <Modal.Container size="full" scroll="inside">
          <Modal.Dialog className={`${fullscreenDialogClass} ${className}`}>
            {children}
          </Modal.Dialog>
        </Modal.Container>
      </Modal.Backdrop>
    </Modal>
  );
}

export function FullscreenDialogHeader({
  title,
  titleId,
  subtitle,
  actions,
  nested,
  onClose,
  closeShortcut,
}: {
  title?: string;
  titleId?: string;
  subtitle?: ReactNode;
  actions?: ReactNode;
  nested?: boolean;
  onClose: () => void;
  closeShortcut?: string;
}) {
  const { t } = useI18n();
  const titleClass = "truncate text-base leading-tight font-medium";
  return (
    <header className="flex min-h-14 shrink-0 items-center gap-2 border-b border-border px-3 py-1.5">
      <div className="min-w-0 flex-1">
        {titleId ? (
          <h2 id={titleId} className={titleClass} title={title}>
            {title}
          </h2>
        ) : (
          <Modal.Heading className={titleClass} title={title}>
            {title}
          </Modal.Heading>
        )}
        {subtitle && (
          <div className="truncate text-xs text-muted">{subtitle}</div>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {actions}
        <FullscreenDialogAction
          icon={nested ? "back" : "close"}
          label={t(nested ? "Zurück" : "Schließen")}
          onPress={onClose}
          ref={
            closeShortcut
              ? (element) => {
                  // React Aria filters aria-keyshortcuts from Button props.
                  element?.setAttribute("aria-keyshortcuts", closeShortcut);
                }
              : undefined
          }
        />
      </div>
    </header>
  );
}

export function FullscreenDialogAction({
  icon,
  label,
  onPress,
  isPending,
  ref,
}: Pick<ButtonProps, "onPress" | "isPending"> & {
  icon: ComponentProps<typeof Icon>["name"];
  label: string;
  ref?: Ref<HTMLButtonElement>;
}) {
  return (
    <Button
      ref={ref}
      variant="ghost"
      isIconOnly
      isPending={isPending}
      className={fullscreenActionClass}
      aria-label={label}
      render={(props) => <button {...props} title={label} />}
      onPress={onPress}
    >
      {isPending ? (
        <Spinner size="sm" aria-hidden="true" />
      ) : (
        <Icon name={icon} />
      )}
    </Button>
  );
}

export function FullscreenDownload({
  href,
  name,
}: {
  href: string;
  name: string;
}) {
  const { t } = useI18n();
  const label = t("Herunterladen");
  return (
    <a
      href={href}
      download={name}
      aria-label={label}
      title={label}
      className={buttonVariants({
        variant: "ghost",
        isIconOnly: true,
        className: fullscreenActionClass,
      })}
    >
      <Icon name="download" />
    </a>
  );
}

export function FullscreenLoading({
  label,
  showLabel = false,
}: {
  label: string;
  showLabel?: boolean;
}) {
  return (
    <div
      className="absolute inset-0 z-10 grid place-items-center bg-background"
      role="status"
    >
      <Spinner aria-hidden="true" />
      <span
        className={
          showLabel
            ? "absolute inset-x-4 top-[calc(50%+1.5rem)] text-center text-sm text-muted"
            : "sr-only"
        }
      >
        {label}
      </span>
    </div>
  );
}
