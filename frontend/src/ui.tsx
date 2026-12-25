import {
  Alert,
  Button,
  Modal,
  Spinner,
  type ModalContainerProps,
} from "@heroui/react";
import type { ReactNode } from "react";
import { useRef, useState, useSyncExternalStore } from "react";
import { useAPI } from "./api";
import { connectionErrorMessage } from "./connection";
import { useI18n } from "./preferences";

export function Failure({
  message,
  onRetry,
}: {
  message?: string;
  onRetry?: () => void;
}) {
  const { t } = useI18n();
  // Transport failures are announced once by Notifications, across all routes.
  if (!message || message === connectionErrorMessage) {
    return null;
  }

  return (
    <Alert role="alert" status="danger" className="min-w-0">
      <Alert.Indicator />
      <Alert.Content className="min-w-0">
        <Alert.Title className="whitespace-pre-wrap break-words">
          {t(message)}
        </Alert.Title>
        {onRetry && (
          <Button className="mt-2 min-h-11" variant="ghost" onPress={onRetry}>
            {t("Erneut versuchen")}
          </Button>
        )}
      </Alert.Content>
    </Alert>
  );
}

export function Loading() {
  const { t } = useI18n();
  const api = useAPI();
  const interrupted = useSyncExternalStore(
    api.connection.subscribe,
    api.connection.snapshot,
  );

  if (interrupted) {
    return (
      <div className="p-12 text-center text-sm text-muted">
        {t("Warten auf Verbindung …")}
      </div>
    );
  }

  return (
    <div className="flex min-h-40 items-center justify-center gap-3 px-6 py-12 text-sm text-muted">
      <Spinner aria-label={t("Laden")} size="sm" />
      <span aria-hidden="true">{t("Laden")} …</span>
    </div>
  );
}

export function Empty({
  children,
  action,
}: {
  children: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center gap-4 px-6 py-12 text-center text-sm leading-6 text-muted">
      <div>{children}</div>
      {action}
    </div>
  );
}

export function Title({
  children,
  action,
  description,
}: {
  children: ReactNode;
  action?: ReactNode;
  description?: ReactNode;
}) {
  return (
    <header className="mb-7 flex min-w-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 pb-2">
      <h1 className="min-w-0 flex-1 basis-36 break-words text-2xl font-medium">
        {children}
      </h1>
      {action && (
        <div className="flex max-w-full flex-wrap items-center gap-2 [&_button]:max-w-full [&_button]:whitespace-normal">
          {action}
        </div>
      )}
      {description && (
        <div className="basis-full">
          <p className="max-w-2xl text-sm leading-6 text-muted">
            {description}
          </p>
        </div>
      )}
    </header>
  );
}

export function Inspect({
  title,
  children,
  onClose,
  isBusy = false,
  placement,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
  isBusy?: boolean;
  placement?: ModalContainerProps["placement"];
}) {
  const { t } = useI18n();
  return (
    <Modal
      isOpen
      onOpenChange={(open) => {
        if (!open && !isBusy) onClose();
      }}
    >
      <Modal.Backdrop
        isDismissable={!isBusy}
        isKeyboardDismissDisabled={isBusy}
      >
        <Modal.Container size="lg" scroll="inside" placement={placement}>
          <Modal.Dialog>
            <Modal.CloseTrigger
              className="size-11"
              aria-label={t("Schließen")}
              isDisabled={isBusy}
            />
            <Modal.Header className="shrink-0 pr-12">
              <Modal.Heading>{title}</Modal.Heading>
            </Modal.Header>
            <Modal.Body className="text-foreground">{children}</Modal.Body>
          </Modal.Dialog>
        </Modal.Container>
      </Modal.Backdrop>
    </Modal>
  );
}

export function useAction() {
  const [error, setError] = useState("");
  const [pendingCount, setPendingCount] = useState(0);
  const pending = useRef(new Set<string>());

  async function run(
    action: () => Promise<unknown>,
    key = "default",
    { announce = true } = {},
  ) {
    if (pending.current.has(key)) {
      return;
    }

    pending.current.add(key);
    setPendingCount(pending.current.size);
    setError("");

    try {
      await action();
      if (announce) {
        window.dispatchEvent(
          new CustomEvent("zentrale:notice", { detail: "Erfolgreich" }),
        );
      }
    } catch (error) {
      if ((error as Error).name !== "CancelledMutation")
        setError((error as Error).message);
    } finally {
      pending.current.delete(key);
      setPendingCount(pending.current.size);
    }
  }

  return {
    error,
    busy: pendingCount > 0,
    isPending: (key: string) => pending.current.has(key),
    run,
    clearError: () => setError(""),
  };
}
