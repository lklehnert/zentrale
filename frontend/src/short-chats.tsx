import { useSidebar } from "./shell";
import { PrivateChat } from "./private-chat";
import { Button, Link, buttonVariants } from "@heroui/react";
import { useCallback, useEffect, useState } from "react";
import { ActionsMenu, type MenuAction } from "./actions-menu";
import { ConversationFiles } from "./workspace-files";
import { AgentComposer } from "./agent-composer";
import { type Transcript, transcriptFields } from "./agent-transcript";
import { AgentView } from "./agent-view";
import { useAPI, useQuery } from "./api";
import { MoreButton } from "./batches";
import { ChatModelSelect, chatModelFields } from "./chat-model-select";
import type { ModelChoice, ModelProvider } from "./generated";
import { Icon } from "./icons";
import { modelSelectionKey, type ModelSelection } from "./model-selection";
import { ModelChooser, type CatalogModel } from "./models";
import { useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { RustDialog } from "./rust-dialog";
import { ChatHeader } from "./chat-header";
import { ContextDetails } from "./context-window";
import { Failure, Inspect, Loading, useAction } from "./ui";

type Chat = { id: string; name: string; status: string };
const chatPageSize = 20;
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
  const [temporary, setTemporary] = useState(false);
  const closePrivate = useCallback(() => setTemporary(false), []);
  const focusDraft = useSidebar()?.focusDraft;
  useEffect(() => {
    if (focusDraft) closePrivate();
  }, [focusDraft, closePrivate]);
  const draftURL = location.href;
  const [choice, setChoice] = useState<ModelSelection>();
  const [catalogModel, setCatalogModel] = useState<CatalogModel>();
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
    modelProviders(includePersonal:true) { id name kind personal }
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
          providerKind: privateProvider.kind,
          reasoningLevels: model?.reasoningLevels ?? null,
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

  if (temporary) return <PrivateChat close={closePrivate} />;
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
            <h1 className="truncate text-lg font-medium">
              {t("Regulärer Chat")}
            </h1>
          )
        }
      >
        <Button variant="secondary" onPress={() => setTemporary(true)}>
          {t("Privater Chat")}
        </Button>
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
            setCatalogModel(model);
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
      <ConversationFiles>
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
      </ConversationFiles>
    </section>
  );
}

function ShortChat({ chatId }: { chatId: string }) {
  const { t } = useI18n();
  const api = useAPI();
  const { data, error } = useQuery<{
    conversation: Transcript & { permission: string; archived: boolean };
  }>(
    `query($id:String!){conversation(id:$id){permission archived ${transcriptFields} }}`,
    { id: chatId },
  );
  const chat = data?.conversation;
  if (chat?.agent?.id === chatId && !error) {
    const readOnly =
      chat.archived || !["owner", "editor"].includes(chat.permission);
    return <AgentView data={chat} readOnly={readOnly} />;
  }

  return (
    <section>
      <ChatHeader
        title={<h1 className="text-lg font-medium">{t("Regulärer Chat")}</h1>}
      />
      {error ? (
        <Failure message={error} onRetry={() => api.refresh()} />
      ) : (
        <Loading />
      )}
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
  const [pageCount, setPageCount] = useState(1);
  const [pages, setPages] = useState<ChatHistoryPageData[]>([]);
  const [renaming, setRenaming] = useState<Chat>();
  const receive = useCallback((index: number, page: ChatHistoryPageData) => {
    setPages((current) => {
      const next = current.slice();
      next[index] = page;
      return next;
    });
  }, []);
  const showMore = useCallback(() => {
    setPageCount((current) => (current === pageCount ? current + 1 : current));
  }, [pageCount]);
  const subscriptions = Array.from({ length: pageCount }, (_, index) => (
    <ChatHistoryPage
      key={index}
      index={index}
      pinned={pinned}
      receive={receive}
    />
  ));
  const chats = new Map<string, Chat>();
  for (const page of pages) {
    for (const chat of page?.chats?.slice(0, chatPageSize) ?? []) {
      if (!chats.has(chat.id)) chats.set(chat.id, chat);
    }
  }
  const error = pages.find((page) => page?.error)?.error;
  const hasMore =
    !error && (pages[pageCount - 1]?.chats?.length ?? 0) > chatPageSize;
  const label = t(pinned ? "Angeheftet" : "Unterhaltungsverlauf");

  const content = (!pinned ||
    error ||
    action.error ||
    chats.size > 0 ||
    renaming) && (
    <div>
      {pinned && (
        <h3 className="px-2 py-2 text-xs font-medium text-muted">{label}</h3>
      )}
      <Failure
        message={error || action.error}
        onRetry={error ? () => api.refresh() : undefined}
      />
      {!pinned && pages[0]?.chats && !error && !chats.size && (
        <p className="px-3 py-2 text-xs text-muted">
          {t("Noch keine Unterhaltungen")}
        </p>
      )}
      <ul aria-label={label}>
        {[...chats.values()].map((chat) => (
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
                          "mutation($id:String!,$pinned:Boolean!){setConversationPinned(id:$id,pinned:$pinned)}",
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
      <MoreButton batch={{ hasMore, showMore }} />
      {renaming && (
        <RustDialog
          mode="rename"
          value={{ id: renaming.id, name: renaming.name }}
          onClose={() => setRenaming(undefined)}
        />
      )}
    </div>
  );
  return (
    <>
      {subscriptions}
      {content}
    </>
  );
}

type ChatHistoryPageData = { chats?: Chat[]; error: string };

function ChatHistoryPage({
  index,
  pinned,
  receive,
}: {
  index: number;
  pinned: boolean;
  receive: (index: number, page: ChatHistoryPageData) => void;
}) {
  const { data, error } = useQuery<{ conversations: Chat[] }>(
    `query($limit:Int!,$offset:Int!,$pinned:Boolean!){
      conversations(limit:$limit,offset:$offset,pinned:$pinned){id name status}
    }`,
    { limit: chatPageSize + 1, offset: index * chatPageSize, pinned },
  );
  useEffect(
    () => receive(index, { chats: data?.conversations, error }),
    [data, error, index, receive],
  );
  return null;
}
