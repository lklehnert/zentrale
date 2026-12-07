import { Button, Link, buttonVariants } from "@heroui/react";
import { useState } from "react";
import { ActionsMenu, type MenuAction } from "./actions-menu";
import { AgentComposer } from "./agent-composer";
import { AgentView } from "./agent-view";
import { useAPI, useQuery } from "./api";
import { ChatModelSelect, chatModelFields } from "./chat-model-select";
import type { LanguageModel, ModelChoice, ModelProvider } from "./generated";
import { Icon } from "./icons";
import { modelSelectionKey, type ModelSelection } from "./model-selection";
import { ModelChooser } from "./models";
import { useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { RenameConversation } from "./rename-conversation";
import { ChatHeader } from "./chat-header";
import { ContextDetails } from "./context-window";
import { Failure, Inspect, Loading, useAction } from "./ui";

type Chat = { id: string; name: string; status: string };
const chatPageSize = 8;
export const newChatHref = "#/chats";

function chatHref(id: string) {
  return `${newChatHref}/${encodeURIComponent(id)}`;
}

export function ShortChats({
  chatId,
  persistDraft,
}: {
  chatId: string;
  persistDraft: boolean;
}) {
  return chatId ? (
    <ShortChat key={chatId} chatId={chatId} />
  ) : (
    <NewShortChat
      key={persistDraft ? "draft" : "home"}
      persistDraft={persistDraft}
    />
  );
}

function NewShortChat({ persistDraft }: { persistDraft: boolean }) {
  const { t } = useI18n();
  const draftURL = location.href;
  const [choice, setChoice] = useState<ModelSelection>();
  const [catalogModel, setCatalogModel] = useState<LanguageModel>();
  const [picking, setPicking] = useState(false);
  const [showContext, setShowContext] = useState(false);
  const { data, error } = useQuery<{
    shortChatModelOptions: {
      presets: ModelChoice[] | null;
      defaults: { main: ModelChoice };
    };
    modelProviders: ModelProvider[];
  }>(`{
    shortChatModelOptions {
      presets { ${chatModelFields} contextWindow }
      defaults { main { ${chatModelFields} contextWindow } }
    }
    modelProviders(includePersonal:true) { id name personal }
  }`);
  const options = data?.shortChatModelOptions;
  const privateProviders = (data?.modelProviders ?? []).filter(
    (provider) => provider.personal,
  );
  const privateProvider = privateProviders.find(
    (provider) => provider.id === choice?.providerId,
  );
  const presets = options?.presets ?? [];
  const preset =
    choice &&
    presets.find(
      (preset) => modelSelectionKey(preset) === modelSelectionKey(choice),
    );
  const model =
    catalogModel?.providerId === choice?.providerId &&
    catalogModel?.id === choice?.modelId
      ? catalogModel
      : undefined;
  const personalChoice =
    !preset && choice && privateProvider
      ? {
          ...choice,
          providerName: privateProvider.name,
          displayName: model?.name || choice.modelId,
          contextWindow: model?.contextWindow ?? null,
        }
      : undefined;
  const selected = preset ?? personalChoice;
  const actions: MenuAction[] = [];
  if (privateProviders.length > 0) {
    actions.push({
      id: "personal-model",
      label: t("Persönliches Modell"),
      onAction: () => setPicking(true),
    });
  }
  if (options) {
    actions.push({
      id: "context",
      label: t("Kontextfenster"),
      onAction: () => setShowContext(true),
    });
  }

  return (
    <section data-short-chat-draft>
      <ChatHeader
        title={
          options ? (
            <div className="min-w-0">
              <ChatModelSelect
                presets={
                  personalChoice ? [personalChoice, ...presets] : presets
                }
                value={selected ?? options.defaults.main}
                onChange={setChoice}
              />
            </div>
          ) : (
            <h1 className="truncate text-lg font-medium">{t("Kurzchat")}</h1>
          )
        }
      >
        {actions.length > 0 && (
          <ActionsMenu label={t("Unterhaltungsaktionen")} actions={actions} />
        )}
      </ChatHeader>
      {showContext && (
        <Inspect
          title={t("Kontextfenster")}
          onClose={() => setShowContext(false)}
        >
          <ContextDetails
            limit={(selected ?? options?.defaults.main)?.contextWindow}
          />
        </Inspect>
      )}
      {picking && (
        <ModelChooser
          title={t("Persönliches Modell")}
          providers={privateProviders}
          value={choice ?? { providerId: "", modelId: "", reasoningLevel: "" }}
          onChange={(choice, model) => {
            setChoice(choice);
            if (model) setCatalogModel(model);
          }}
          onClose={() => setPicking(false)}
        />
      )}
      <Failure message={error} />
      <div className="mx-auto max-w-xl px-2 pt-[min(15vh,8rem)] pb-40 text-center">
        <h1 className="text-2xl font-medium tracking-tight">
          {t("Neue Unterhaltung")}
        </h1>
      </div>
      <AgentComposer
        agentId="draft-short-chat"
        persistDraft={persistDraft}
        inputs={[]}
        following
        latest={() => {}}
        autoFocus
        shortChat
        initialChatModel={selected ? choice : undefined}
        onShortChatStarted={(id) => {
          if (location.href === draftURL)
            location.replace(`${chatHref(id)}?compose=1`);
        }}
      />
    </section>
  );
}

function ShortChat({ chatId }: { chatId: string }) {
  const { t } = useI18n();
  const { data, error } = useQuery<{ shortChat: Chat }>(
    "query($id:String!){shortChat(id:$id){id name}}",
    { id: chatId },
  );

  if (data?.shortChat && !error)
    return <AgentView agentId={data.shortChat.id} />;

  return (
    <section>
      <ChatHeader
        title={<h1 className="text-lg font-medium">{t("Kurzchat")}</h1>}
      />
      {error ? <Failure message={error} /> : <Loading />}
    </section>
  );
}

export function SidebarChatHistory({
  onNavigate,
}: {
  onNavigate?: () => void;
}) {
  const { t } = useI18n();
  const { page, projectId } = useRoute();
  const activeId = page === "chats" ? projectId : "";

  return (
    <section aria-label={t("Unterhaltungen")} className="space-y-2">
      <h2 className="flex min-h-11 items-center px-2 text-sm font-semibold">
        {t("Unterhaltungen")}
      </h2>
      <ChatHistoryGroup pinned activeId={activeId} onNavigate={onNavigate} />
      <ChatHistoryGroup activeId={activeId} onNavigate={onNavigate} />
    </section>
  );
}

function ChatHistoryGroup({
  pinned = false,
  activeId,
  onNavigate,
}: {
  pinned?: boolean;
  activeId: string;
  onNavigate?: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const action = useAction();
  const [offset, setOffset] = useState(0);
  const [renaming, setRenaming] = useState<Chat>();
  const { data, error, loading } = useQuery<{ shortChats: Chat[] }>(
    `query($limit:Int!,$offset:Int!,$pinned:Boolean!){
      shortChats(limit:$limit,offset:$offset,pinned:$pinned){id name status}
    }`,
    { limit: chatPageSize + 1, offset, pinned },
  );
  const chats = data?.shortChats ?? [];
  const label = t(pinned ? "Angeheftet" : "Unterhaltungsverlauf");

  if (
    pinned &&
    !error &&
    !action.error &&
    !chats.length &&
    offset === 0 &&
    !renaming
  )
    return null;

  return (
    <details open className="group/chat-group">
      <summary className="flex min-h-9 cursor-pointer list-none items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-muted hover:bg-default [&::-webkit-details-marker]:hidden">
        <Icon
          name="chevron"
          className="size-3.5 -rotate-90 group-open/chat-group:rotate-0"
        />
        {label}
      </summary>
      <Failure
        message={error || action.error}
        onRetry={error ? () => api.refresh() : undefined}
      />
      {!pinned && !loading && !error && !chats.length && offset === 0 && (
        <p className="px-3 py-2 text-xs text-muted">
          {t("Noch keine Unterhaltungen")}
        </p>
      )}
      <ul aria-label={label}>
        {chats.slice(0, chatPageSize).map((chat) => (
          <li key={chat.id} className="flex min-w-0 items-center">
            <Link
              href={chatHref(chat.id)}
              onPress={onNavigate}
              aria-current={activeId === chat.id ? "page" : undefined}
              className={buttonVariants({
                variant: activeId === chat.id ? "secondary" : "ghost",
                className: "min-h-10 min-w-0 flex-1 justify-start gap-2 px-3",
              })}
            >
              <Icon
                name={pinned ? "pin" : "chat"}
                className="size-4 text-muted"
              />
              <span className="truncate" title={chat.name}>
                {chat.name}
              </span>
            </Link>
            <ActionsMenu
              label={t("Aktionen für {name}", { name: chat.name })}
              isDisabled={action.busy}
              actions={[
                {
                  id: "pin",
                  label: t(pinned ? "Loslösen" : "Anheften"),
                  onAction: () =>
                    void action.run(
                      () =>
                        api.mutate(
                          "mutation($id:String!,$pinned:Boolean!){setShortChatPinned(id:$id,pinned:$pinned)}",
                          { id: chat.id, pinned: !pinned },
                          { announce: false },
                        ),
                      "default",
                      { announce: false },
                    ),
                },
                {
                  id: "rename",
                  label: t("Umbenennen"),
                  isDisabled:
                    chat.status === "running" || chat.status === "waiting",
                  onAction: () => setRenaming(chat),
                },
                {
                  id: "delete",
                  label: t("Entfernen"),
                  destructive: true,
                  onAction: () =>
                    void action.run(async () => {
                      await api.removeAgent(chat.id);
                      if (location.hash.split("?")[0] === chatHref(chat.id))
                        location.replace(newChatHref);
                    }),
                },
              ]}
            />
          </li>
        ))}
      </ul>
      {(offset > 0 || chats.length > chatPageSize) && (
        <div className="flex justify-between gap-3">
          <Button
            variant="ghost"
            size="sm"
            isDisabled={offset === 0}
            onPress={() =>
              setOffset((value) => Math.max(0, value - chatPageSize))
            }
          >
            {t("Zurück")}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            isDisabled={chats.length <= chatPageSize}
            onPress={() => setOffset((value) => value + chatPageSize)}
          >
            {t("Weiter")}
          </Button>
        </div>
      )}
      {renaming && (
        <RenameConversation
          agent={renaming}
          onClose={() => setRenaming(undefined)}
        />
      )}
    </details>
  );
}
