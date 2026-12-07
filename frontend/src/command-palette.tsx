import { createContext, useContext, useEffect, useState } from "react";
import { Button } from "@heroui/react";
import { useQuery } from "./api";
import { conversationHref, navigate, useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { useSidebarProjects } from "./sidebar-projects";
import { Failure, Inspect, Loading } from "./ui";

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
  const { t } = useI18n();
  const { page, projectId } = useRoute();
  const projects = useSidebarProjects();
  const projectAgentsEnabled = page === "projects" && Boolean(projectId);
  const agents = useQuery<{ agents: { id: string; name: string }[] }>(
    "query($id:String!){agents(projectId:$id,limit:500){id name}}",
    { id: projectId },
    { enabled: projectAgentsEnabled },
  );
  const [query, setQuery] = useState("");
  const loading = projects.loading || (projectAgentsEnabled && agents.loading);
  const entries = [
    ...commands,
    ...(projects.data?.projects ?? []).map((project) => ({
      id: `project:${project.id}`,
      label: `${t("Projekt")}: ${project.name}`,
      run: () => navigate("projects", project.id),
    })),
    ...(projectAgentsEnabled ? (agents.data?.agents ?? []) : []).map(
      (agent) => ({
        id: `agent:${agent.id}`,
        label: `${t("Agent")}: ${agent.name}`,
        run: () => {
          location.hash = conversationHref(projectId, agent.id);
        },
      }),
    ),
  ].filter(({ label }) =>
    label.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()),
  );

  function run(entry: PaletteCommand) {
    onClose();
    requestAnimationFrame(entry.run);
  }

  return (
    <Inspect title={t("Befehlspalette")} onClose={onClose}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (entries[0]) run(entries[0]);
        }}
      >
        <input
          autoFocus
          aria-label={t("Aktion, Projekt oder Agent suchen")}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          className="w-full rounded border border-border bg-background p-3"
        />
        <ul className="mt-2 max-h-[50dvh] overflow-y-auto">
          {entries.map((entry) => (
            <li key={entry.id}>
              <Button
                type="button"
                variant="ghost"
                className="h-auto min-h-11 w-full justify-start whitespace-normal text-left"
                onPress={() => run(entry)}
              >
                {entry.label}
              </Button>
            </li>
          ))}
        </ul>
        {loading && !entries.length && <Loading />}
        <Failure
          message={
            projects.error || (projectAgentsEnabled ? agents.error : undefined)
          }
        />
        {!entries.length && !loading && (
          <p className="text-muted">{t("Keine Treffer")}</p>
        )}
      </form>
    </Inspect>
  );
}
