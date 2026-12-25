import { Button } from "@heroui/react";
import { useLayoutEffect, useRef, useState } from "react";

import { useAPI } from "./api";
import { createPortal } from "react-dom";
import type {
  CommitIdentity,
  GitConnection,
  LanguageModel,
  Project,
  User,
} from "./generated";
import { loadRust } from "./rust";
import { Failure, Inspect } from "./ui";

type Dialog =
  | {
      mode: "palette";
      value: { current: string; commands: { id: string; label: string }[] };
    }
  | { mode: "create"; value: { workspaceId: string } }
  | { mode: "authenticate"; value: { setup: boolean } }
  | { mode: "rename"; value: { id: string; name: string } }
  | { mode: "metadata"; value: LanguageModel }
  | { mode: "identity"; value: CommitIdentity }
  | {
      mode: "provider";
      value: { initial: Record<string, unknown>; owner?: string };
    }
  | {
      mode: "model-choice";
      value: {
        title: string;
        providers: { id: string; name: string }[];
        role: string;
        current: unknown;
        projectId?: string;
      };
    }
  | { mode: "model-policy" | "provider-login"; value: { id: string } }
  | {
      mode: "workspace";
      value: { project: Project; title: string; keys: boolean };
    }
  | { mode: "connect-source"; value: { projectId: string } }
  | {
      mode: "source";
      value: { input: Record<string, unknown>; sshKeys: unknown[] };
    }
  | { mode: "git-connect" | "git-configure"; value: GitConnection }
  | {
      mode: "review";
      value: { agentId: string; write: boolean; comment: boolean };
    }
  | {
      mode: "conversation" | "share" | "agent-ssh";
      value: { agentId: string; projectId?: string };
    }
  | { mode: "key"; value: { action: string; personal: boolean; key?: unknown } }
  | { mode: "pool"; value: { id?: string; personal: boolean } }
  | { mode: "machine"; value: { id?: string; owner?: string } }
  | { mode: "archive" | "move"; value: Project }
  | { mode: "user" | "grants"; value: User }
  | {
      mode:
        | "hf-token"
        | "hf-oauth"
        | "hf-configure"
        | "hf-disconnect"
        | "model-defaults"
        | "model-releases"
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
}: Dialog & { onClose: (savedId?: string) => void }) {
  const api = useAPI();
  // An open mobile drawer makes its siblings inert. Keep nested dialogs
  // inside the same focus scope until their trigger becomes active again.
  const [host] = useState(
    () =>
      document.querySelector('#primary-navigation[role="dialog"]') ??
      document.body,
  );
  // Background updates must not reset a form while it is being edited.
  const [initial] = useState(() => JSON.stringify(value ?? {}));
  // A menu item disappears while the asynchronous form loads. Keep its
  // trigger so keyboard focus survives that transition on fast loads too.
  const [trigger] = useState(() =>
    document.activeElement
      ?.closest('[role="menu"]')
      ?.getAttribute("aria-labelledby"),
  );
  const panel = useRef<HTMLDialogElement>(null);
  const [error, setError] = useState("");
  const closed = useRef(false);
  function finish(dialog: HTMLDialogElement) {
    if (
      dialog !== panel.current ||
      closed.current ||
      dialog.open ||
      dialog.hasAttribute("data-loading") ||
      dialog.hasAttribute("data-parent")
    )
      return;
    closed.current = true;
    if (mode !== "authenticate" && dialog.returnValue === "saved")
      api.invalidateQueries();
    if (trigger)
      document.getElementById(trigger)?.focus({ preventScroll: true });
    onClose(
      mode === "model-choice" || mode === "review" || mode === "palette"
        ? dialog.returnValue || undefined
        : dialog.dataset.savedId,
    );
  }
  useLayoutEffect(() => {
    let active = true;
    let close: (() => void) | undefined;
    void loadRust()
      .then((rust) => {
        if (!active || !panel.current) return;
        let unsubscribe: (() => void) | undefined;
        rust.open_panel(mode, initial, (message: string) => {
          unsubscribe?.();
          unsubscribe = undefined;
          const { type, requestId, query, variables } = JSON.parse(message);
          if (type !== "subscribe" || !active) return;
          const deliver = (result: unknown) => {
            if (active) rust.panel_reply(JSON.stringify({ requestId, result }));
          };
          unsubscribe = api.watch(
            query,
            variables,
            (data) => deliver({ data }),
            (error) => deliver({ errors: [{ message: error.message }] }),
          );
        });
        close = rust.close_panel;
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
      close?.();
    };
  }, [api, initial, mode]);

  if (error)
    return (
      <Inspect
        title={(value && "name" in value && value.name) || "Zentrale"}
        onClose={onClose}
      >
        <Failure message={error} />
      </Inspect>
    );
  const view = (
    <>
      <link rel="stylesheet" href="/app/panel.css" />
      <dialog
        id="panel"
        data-login={mode === "authenticate" ? "" : undefined}
        data-slot="modal-dialog"
        data-react-aria-top-layer="true"
        ref={panel}
        aria-labelledby="heading"
        onSubmit={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          event.stopPropagation();
          if (
            mode === "palette" &&
            (event.ctrlKey || event.metaKey) &&
            event.key.toLowerCase() === "k" &&
            !event.altKey &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            if (!event.repeat) event.currentTarget.close();
          }
        }}
        onBeforeToggle={(event) => {
          if (event.newState === "closed") {
            const dialog = event.currentTarget;
            // Native close fires on a later frame. Let Rust finish setting
            // the result or opening a child before releasing this host.
            queueMicrotask(() => finish(dialog));
          }
        }}
        onClose={(event) => finish(event.currentTarget)}
      />
    </>
  );
  return mode === "authenticate" ? view : createPortal(view, host);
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
