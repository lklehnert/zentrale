import { Button } from "@heroui/react";
import { createContext, useContext, useEffect, useState } from "react";
import {
  Autocomplete,
  Collection,
  Dialog,
  Header,
  Input,
  ListBox,
  ListBoxItem,
  ListBoxSection,
  Modal,
  ModalOverlay,
  TextField,
} from "react-aria-components";
import type { ComponentProps } from "react";

import { useQuery } from "./api";
import type { ConversationDirectoryEntry } from "./generated";
import { Icon } from "./icons";
import { conversationHref, navigate, useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { canWriteSidebarProject, useSidebarProjects } from "./sidebar-projects";
import { Failure, Loading } from "./ui";

export type PaletteCommand = {
  id: string;
  label: string;
  run: () => void;
  icon?: ComponentProps<typeof Icon>["name"];
};

type Entry = PaletteCommand & {
  emoji?: string | null;
  kind: string;
  projectName?: string;
};

export const PaletteContext = createContext<{
  open: () => void;
  register: (commands: PaletteCommand[]) => () => void;
} | null>(null);

export function usePaletteCommands(commands: PaletteCommand[]) {
  const palette = useContext(PaletteContext);
  useEffect(() => palette?.register(commands), [palette, commands]);
}

function searchText(value: string) {
  return value
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLocaleLowerCase()
    .trim()
    .replace(/\s+/g, " ");
}

function matchRank(entry: Entry, query: string, terms: string[]) {
  const label = searchText(entry.label);
  if (label === query) return 0;
  if (label.startsWith(query)) return 1;
  if (label.includes(query)) return 2;
  const searchable = searchText(
    `${entry.kind} ${entry.projectName ?? ""} ${label}`,
  );
  if (terms.every((term) => searchable.includes(term))) return 3;
  if (terms.length === 1) {
    let position = 0;
    for (const character of query) {
      position = label.indexOf(character, position) + 1;
      if (!position) return Infinity;
    }
    return 4;
  }
  return Infinity;
}

const keycap =
  "inline-flex min-w-5 items-center justify-center rounded border border-separator bg-background px-1 text-[11px] leading-5 text-muted";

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
  const conversations = useQuery<{
    conversationDirectory: ConversationDirectoryEntry[];
  }>("query { conversationDirectory { id name projectId projectName } }");
  const [query, setQuery] = useState("");
  const search = searchText(query);
  const loading = projects.loading || conversations.loading;
  const directory = conversations.data?.conversationDirectory ?? [];
  function conversationEntry(chat: ConversationDirectoryEntry): Entry {
    return {
      id: `conversation:${chat.id}`,
      label: chat.name,
      kind: t(chat.projectId ? "Agent" : "Kurzchat"),
      projectName: chat.projectName,
      icon: "chat",
      run: () => {
        if (chat.projectId)
          location.hash = conversationHref(chat.projectId, chat.id);
        else navigate("chats", chat.id);
      },
    };
  }
  const groups: { id: string; label: string; items: Entry[] }[] = [
    {
      id: "actions",
      label: t("Aktionen"),
      items: commands
        .filter(
          (c) =>
            c.id !== "new-agent" ||
            projects.data?.projects?.some(canWriteSidebarProject),
        )
        .map((command) => ({
          ...command,
          kind: t("Aktion"),
        })),
    },
    {
      id: "projects",
      label: t("Projekte"),
      items: (projects.data?.projects ?? []).map((project) => ({
        id: `project:${project.id}`,
        label: project.name,
        kind: t("Projekt"),
        icon: "projects",
        emoji: project.emoji,
        run: () => navigate("projects", project.id),
      })),
    },
    {
      id: "agents",
      label: t("Agenten"),
      items: directory
        .filter(
          (chat) =>
            chat.projectId &&
            (search || (page === "projects" && chat.projectId === projectId)),
        )
        .map(conversationEntry),
    },
    {
      id: "chats",
      label: t("Unterhaltungen"),
      items: directory
        .filter((chat) => !chat.projectId)
        .slice(0, search ? undefined : 8)
        .map(conversationEntry),
    },
  ];
  const all = groups.flatMap((group) => group.items);
  const terms = search.split(" ");
  const entries = search
    ? all
        .map((entry) => ({ entry, rank: matchRank(entry, search, terms) }))
        .filter(({ rank }) => Number.isFinite(rank))
        .sort((a, b) => a.rank - b.rank)
        .map(({ entry }) => entry)
    : all;

  function option(entry: Entry) {
    return (
      <ListBoxItem
        id={entry.id}
        textValue={[entry.label, entry.kind, entry.projectName]
          .filter(Boolean)
          .join(" · ")}
        className="group flex min-h-11 cursor-pointer items-center gap-3 rounded-lg px-2.5 text-sm outline-none data-[focused]:bg-accent/12 data-[hovered]:bg-default/65 data-[focused]:data-[hovered]:bg-accent/12 sm:min-h-9"
      >
        <span className="flex size-6 shrink-0 items-center justify-center text-muted group-data-[focused]:text-accent">
          {entry.emoji ? (
            <span className="font-emoji" aria-hidden="true">
              {entry.emoji}
            </span>
          ) : (
            <Icon name={entry.icon ?? "arrow"} className="size-[17px]" />
          )}
        </span>
        <span className="min-w-0 flex-1 truncate font-medium">
          {entry.label}
        </span>
        {search && (
          <span className="hidden max-w-[40%] shrink-0 truncate text-xs text-muted sm:inline">
            {entry.projectName || entry.kind}
          </span>
        )}
        <Icon
          name="arrow"
          className="size-3.5 text-accent opacity-0 group-data-[focused]:opacity-100"
        />
      </ListBoxItem>
    );
  }

  function run(entry: PaletteCommand) {
    onClose();
    requestAnimationFrame(entry.run);
  }

  return (
    <ModalOverlay
      isOpen
      isDismissable
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      className="fixed inset-0 z-(--z-index-overlay) flex h-(--visual-viewport-height) items-start justify-center bg-black/35 px-3 pt-[max(0.75rem,env(safe-area-inset-top))] pb-3 motion-safe:data-[entering]:animate-[heroui-overlay-fade-in_120ms_ease-out] sm:px-6 sm:pt-[clamp(2rem,14dvh,8rem)] dark:bg-black/55"
    >
      <Modal className="flex max-h-[min(34rem,100%)] w-full max-w-[38rem] overflow-hidden rounded-2xl border border-separator bg-surface shadow-[0_16px_64px_-16px_rgba(0,0,0,0.5)]">
        <Dialog
          aria-label={t("Befehlspalette")}
          className="flex min-h-0 min-w-0 flex-1 flex-col outline-none"
        >
          <Autocomplete inputValue={query} onInputChange={setQuery}>
            <form
              className="flex min-h-0 flex-col"
              onSubmit={(event) => {
                event.preventDefault();
                if (entries[0]) run(entries[0]);
              }}
            >
              <div className="flex shrink-0 items-center gap-3 border-b border-separator px-3 focus-within:border-accent/35 sm:px-4">
                <Icon name="search" className="size-5 text-muted" />
                <TextField
                  aria-label={t("Aktionen, Projekte und Unterhaltungen suchen")}
                  className="min-w-0 flex-1"
                >
                  <Input
                    autoFocus
                    placeholder={t(
                      "Aktionen, Projekte und Unterhaltungen suchen",
                    )}
                    className="h-13 w-full border-0 bg-transparent text-base text-foreground outline-none placeholder:text-muted sm:h-14"
                  />
                </TextField>
                <Button
                  type="button"
                  variant="ghost"
                  isIconOnly
                  aria-label={t("Schließen")}
                  className="size-11 min-w-0 text-muted sm:h-8 sm:w-auto sm:px-1.5"
                  onPress={onClose}
                >
                  <Icon name="close" className="size-4 sm:hidden" />
                  <span aria-hidden="true" className="hidden sm:inline-flex">
                    <kbd className={keycap}>Esc</kbd>
                  </span>
                </Button>
              </div>
              <div className="min-h-0 overflow-y-auto overscroll-contain px-2 py-2 [scrollbar-width:thin]">
                <ListBox
                  aria-label={t("Befehle")}
                  autoFocus="first"
                  className="outline-none"
                  onAction={(id) => {
                    const entry = entries.find((item) => item.id === id);
                    if (entry) run(entry);
                  }}
                  renderEmptyState={() =>
                    loading ? (
                      <Loading />
                    ) : (
                      <p className="px-3 py-7 text-center text-sm text-muted">
                        {t("Keine Treffer")}
                      </p>
                    )
                  }
                >
                  {search ? (
                    <Collection items={entries}>{option}</Collection>
                  ) : (
                    groups
                      .filter((group) => group.items.length > 0)
                      .map((group) => (
                        <ListBoxSection
                          key={group.id}
                          id={group.id}
                          className="not-first:mt-2"
                        >
                          <Header className="px-2.5 pt-1.5 pb-1 text-xs font-medium text-muted">
                            {group.label}
                          </Header>
                          <Collection items={group.items}>{option}</Collection>
                        </ListBoxSection>
                      ))
                  )}
                </ListBox>
                <Failure message={projects.error || conversations.error} />
              </div>
            </form>
          </Autocomplete>
          <div
            className="hidden shrink-0 items-center gap-4 border-t border-separator bg-background/45 px-4 py-2 text-xs text-muted sm:flex"
            aria-hidden="true"
          >
            <span className="flex items-center gap-1">
              <kbd className={keycap}>↑</kbd>
              <kbd className={keycap}>↓</kbd>
              <span className="ml-1">{t("Navigieren")}</span>
            </span>
            <span className="flex items-center gap-1.5">
              <kbd className={keycap}>↵</kbd>
              {t("Öffnen")}
            </span>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
