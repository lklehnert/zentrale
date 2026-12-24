import { useLayoutEffect, useRef, useState } from "react";

import type { Project } from "./generated";
import { loadRust } from "./rust";
import { Failure, Inspect } from "./ui";

export function WorkspaceDialog({
  project: { id, name, archivePending },
  mode,
  onClose,
}: {
  project: Project;
  mode: "archive" | "share";
  onClose: () => void;
}) {
  const panel = useRef<HTMLDialogElement>(null);
  const [error, setError] = useState("");
  useLayoutEffect(() => {
    let active = true;
    let close: (() => void) | undefined;
    void loadRust()
      .then((rust) => {
        if (!active || !panel.current) return;
        rust.workspace_dialog(id, name, mode === "share", !!archivePending);
        close = rust.close_panel;
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
      close?.();
    };
  }, [id, name, archivePending, mode]);

  return error ? (
    <Inspect title={name} onClose={onClose}>
      <Failure message={error} />
    </Inspect>
  ) : (
    <>
      <link rel="stylesheet" href="/app/panel.css" />
      <dialog
        id="panel"
        ref={panel}
        aria-labelledby="heading"
        onClose={(event) => {
          if (!event.currentTarget.open) onClose();
        }}
      />
    </>
  );
}
