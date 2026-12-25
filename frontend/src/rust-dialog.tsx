import { Button } from "@heroui/react";
import { useLayoutEffect, useRef, useState } from "react";

import { useAPI } from "./api";
import { createPortal } from "react-dom";
import type { Project, User } from "./generated";
import { loadRust } from "./rust";
import { Failure, Inspect } from "./ui";

type Dialog =
  | { mode: "conversation"; value: { agentId: string; projectId?: string } }
  | { mode: "archive" | "share"; value: Project }
  | { mode: "user" | "grants"; value: User }
  | {
      mode:
        | "hf-token"
        | "hf-oauth"
        | "hf-configure"
        | "hf-disconnect"
        | "humanizer"
        | "shares"
        | "vpn"
        | "mail"
        | "memory"
        | "retention"
        | "prompt"
        | "knowledge"
        | "web"
        | "private";
      value?: never;
    };

export function RustDialog({
  mode,
  value,
  onClose,
}: Dialog & { onClose: () => void }) {
  const api = useAPI();
  // Background updates must not reset a form while it is being edited.
  const [initial] = useState(() => JSON.stringify(value ?? {}));
  const panel = useRef<HTMLDialogElement>(null);
  const [error, setError] = useState("");
  useLayoutEffect(() => {
    let active = true;
    let close: (() => void) | undefined;
    void loadRust()
      .then((rust) => {
        if (!active || !panel.current) return;
        rust.open_panel(mode, initial);
        close = rust.close_panel;
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
      close?.();
    };
  }, [initial, mode]);

  return error ? (
    <Inspect
      title={(value && "name" in value && value.name) || "Zentrale"}
      onClose={onClose}
    >
      <Failure message={error} />
    </Inspect>
  ) : (
    createPortal(
      <>
        <link rel="stylesheet" href="/app/panel.css" />
        <dialog
          id="panel"
          ref={panel}
          aria-labelledby="heading"
          onClose={(event) => {
            const dialog = event.currentTarget;
            if (dialog.open || dialog.hasAttribute("data-loading")) return;
            if (dialog.returnValue === "saved") api.invalidateQueries();
            onClose();
          }}
        />
      </>,
      document.body,
    )
  );
}

export function SettingsButton({
  mode,
  label,
  disabled,
}: {
  disabled?: boolean;
  mode: Extract<Dialog, { value?: never }>["mode"];
  label: string;
}) {
  const [open, show] = useState(false);
  return (
    <>
      <Button
        isDisabled={disabled}
        variant="secondary"
        onPress={() => show(true)}
      >
        {label}
      </Button>
      {open && <RustDialog mode={mode} onClose={() => show(false)} />}
    </>
  );
}
