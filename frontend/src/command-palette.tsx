import { createContext, useContext, useEffect } from "react";
import { useRoute } from "./navigation";
import { RustDialog } from "./rust-dialog";

export type PaletteCommand = { id: string; label: string; run: () => void };

export const PaletteContext = createContext<{
  open: () => void;
  register: (commands: PaletteCommand[]) => () => void;
} | null>(null);

export function usePaletteCommands(commands: PaletteCommand[]) {
  const palette = useContext(PaletteContext);
  useEffect(() => palette?.register(commands), [palette, commands]);
}

export function CommandPalette({
  commands,
  onClose,
}: {
  commands: PaletteCommand[];
  onClose: () => void;
}) {
  const { page, projectId } = useRoute();
  return (
    <RustDialog
      mode="palette"
      value={{
        current: page === "projects" ? projectId : "",
        commands: commands.map(({ id, label }) => ({ id, label })),
      }}
      onClose={(key) => {
        onClose();
        const action = commands.find((c) => c.id === key);
        if (action) requestAnimationFrame(action.run);
      }}
    />
  );
}
