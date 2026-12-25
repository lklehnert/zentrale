import { Button, Label, Link, ListBox, Select } from "@heroui/react";
import {
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { loadRust } from "./rust";

import { PERSONAL_RESOURCES } from "./api";
import { MoreButton, useBatch } from "./batches";
import { ResourceContent, useResourcePage } from "./resource-page";
import type { Provider } from "./generated";
import { ProviderModels } from "./models";
import { setRouteParameter, useRoute } from "./navigation";
import { useSessionUser } from "./session";
import { RustDialog } from "./rust-dialog";
import { useI18n } from "./preferences";
import { Empty, Failure, Title } from "./ui";
import { Icon } from "./icons";
import { useMediaQuery } from "./media";

const loginLabels: Record<string, string> = {
  api: "API-Schlüssel",
  device: "ChatGPT-Konto",
  browser: "OpenRouter-Konto",
  oauth: "Google-API-Konto",
};

function isHostedProvider(kind: unknown) {
  return kind === "modal" || kind === "replicate" || kind === "fal";
}

export function Providers({ personal = false }: { personal?: boolean }) {
  const { t } = useI18n();
  const user = useSessionUser();
  const resource = useResourcePage(personal ? PERSONAL_RESOURCES : undefined);
  const { data, mutate } = resource;
  const providers = useBatch(data?.providers ?? []);
  const compact = useMediaQuery("(max-width: 1279px)");
  const { params } = useRoute();
  const [dialog, open] = useState<{
    action: string;
    initial: Record<string, unknown>;
  }>();
  const [catalogRequest, setCatalogRequest] = useState<string>();
  const catalogHeading = useRef<HTMLHeadingElement>(null);
  const selected =
    data?.providers.find(
      (provider) => provider.id === params.get("provider"),
    ) ??
    data?.providers.find((provider) => provider.connected) ??
    data?.providers[0];

  useEffect(() => {
    if (!catalogRequest || selected?.id !== catalogRequest) {
      return;
    }

    // In the stacked layout the catalog can be far below the account list.
    catalogHeading.current?.scrollIntoView({ block: "start" });
    catalogHeading.current?.focus({ preventScroll: true });
    setCatalogRequest(undefined);
  }, [catalogRequest, selected?.id]);

  const create = () =>
    open({ action: "edit", initial: { kind: "openai", authMode: "api" } });
  const account = (provider: Provider) => (
    <Account
      key={provider.id}
      provider={provider}
      selected={selected?.id === provider.id}
      busy={resource.isBusy("provider", provider.id)}
      compact={compact}
      onAction={(action) => {
        if (action === "refresh") {
          void mutate(
            "mutation($providerId:String!){refreshModels(providerId:$providerId)}",
            { providerId: provider.id },
          );
          return;
        }
        if (["show", "models", "login"].includes(action))
          setRouteParameter("provider", provider.id);
        if (action === "show" || action === "models")
          setCatalogRequest(provider.id);
        else open({ action, initial: provider });
      }}
    />
  );

  return (
    <>
      <Title
        description={t(
          "Verbinde einen Zugang, entdecke seine Modelle und wähle die Modelle für deine Agenten.",
        )}
        action={
          <Button className="min-h-11" onPress={create}>
            <Icon name="plus" />
            {t("Provider hinzufügen")}
          </Button>
        }
      >
        {t(personal ? "Persönliche Provider" : "Provider")}
      </Title>
      <Failure message={resource.error} onRetry={resource.retry} />
      <ResourceContent
        resource={resource}
        items={data?.providers}
        empty={t("Keine Provider konfiguriert")}
      >
        <div className="grid min-w-0 items-start gap-7 xl:grid-cols-[15rem_minmax(0,1fr)]">
          <section
            aria-label={t("Provider-Zugänge")}
            className="min-w-0 space-y-3"
          >
            {!compact ? (
              <div className="space-y-2">
                {providers.items.map(account)}
                <MoreButton batch={providers} />
              </div>
            ) : (
              <div className="space-y-3">
                <Select
                  className="gap-2"
                  value={selected?.id ?? null}
                  onChange={(id) =>
                    setRouteParameter("provider", String(id ?? ""))
                  }
                >
                  <Label>{t("Provider-Zugang")}</Label>
                  <Select.Trigger className="min-h-11">
                    <Select.Value />
                    <Select.Indicator />
                  </Select.Trigger>
                  <Select.Popover>
                    <ListBox>
                      {data?.providers.map((provider) => (
                        <ListBox.Item
                          key={provider.id}
                          id={provider.id}
                          textValue={provider.name}
                          aria-label={provider.name}
                          className="min-h-11"
                        >
                          <Label>{provider.name}</Label>
                          <ListBox.ItemIndicator />
                        </ListBox.Item>
                      ))}
                    </ListBox>
                  </Select.Popover>
                </Select>
                {selected && account(selected)}
              </div>
            )}
          </section>
          {selected && (
            <section
              className="min-w-0 space-y-4"
              aria-label={t("Modelle von {name}", { name: selected.name })}
            >
              <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border pb-4">
                <div className="space-y-1.5">
                  <h2
                    ref={catalogHeading}
                    tabIndex={-1}
                    className="scroll-mt-4 text-base font-medium outline-none"
                  >
                    {t("Sprachmodelle")}
                    {!compact && ` · ${selected.name}`}
                  </h2>
                  <p className="text-xs text-muted">
                    {t(
                      selected.kind === "modal"
                        ? selected.modalModelId ||
                          selected.baseUrl?.startsWith("modal://")
                          ? "API-Token (Modal-Funktion)"
                          : "Proxy-Token (Web Function)"
                        : (loginLabels[selected.authMode] ?? selected.authMode),
                    )}
                  </p>
                </div>
                <Link href="#/admin-settings" className="min-h-11 text-xs">
                  {t(
                    isHostedProvider(selected.kind)
                      ? "Humanizer einrichten"
                      : "Standardmodelle ändern",
                  )}{" "}
                  ↗
                </Link>
              </div>
              {selected.catalogStatus === "deploying" ? (
                <p role="status" className="text-sm text-muted">
                  {t("Modal-Humanizer wird bereitgestellt …")}
                </p>
              ) : selected.catalogStatus === "deployment_failed" ? (
                <Failure
                  message={t(selected.catalogError)}
                  onRetry={() => open({ action: "edit", initial: selected })}
                />
              ) : !selected.connected ? (
                <Empty
                  action={
                    <Button
                      className="min-h-11"
                      onPress={() =>
                        selected.authMode === "api"
                          ? open({ action: "edit", initial: selected })
                          : open({ action: "login", initial: selected })
                      }
                    >
                      {t(
                        selected.authMode === "api"
                          ? "Zugang konfigurieren"
                          : "Anmelden",
                      )}
                    </Button>
                  }
                >
                  {t(
                    "Diesen Provider verbinden, um verfügbare Modelle abzurufen.",
                  )}
                </Empty>
              ) : isHostedProvider(selected.kind) ? (
                <p className="text-sm text-muted">
                  {t(
                    "Agenten verwenden diesen Zugang über run_hosted_model mit einem Endpunkt und dessen Eingabedaten.",
                  )}
                </p>
              ) : (
                <>
                  <Failure
                    message={selected.catalogError}
                    onRetry={() =>
                      mutate(
                        "mutation($providerId:String!){refreshModels(providerId:$providerId)}",
                        { providerId: selected.id },
                      )
                    }
                  />
                  {selected.catalogStatus === "loading" && (
                    <p role="status" className="text-sm text-muted">
                      {t("Modelle werden geladen …")}
                    </p>
                  )}
                  <ProviderModels key={selected.id} provider={selected} />
                </>
              )}
            </section>
          )}
        </div>
      </ResourceContent>
      {dialog && (!personal || user?.id) && (
        <RustDialog
          mode="provider"
          value={{ ...dialog, owner: personal ? user?.id : "" }}
          onClose={(id) => {
            open(undefined);
            if (id) setRouteParameter("provider", id);
          }}
        />
      )}
    </>
  );
}

function Account({
  provider,
  selected,
  busy,
  compact,
  onAction,
}: {
  provider: Provider;
  selected: boolean;
  busy: boolean;
  compact: boolean;
  onAction: (key: string) => void;
}) {
  const host = useRef<HTMLElement>(null);
  const { locale } = useI18n();
  const [error, setError] = useState("");
  const handle = useEffectEvent(onAction);
  const source = JSON.stringify(provider);
  useLayoutEffect(() => {
    let active = true;
    void loadRust()
      .then((rust) => {
        if (active) rust.provider_card(host.current, source, compact, handle);
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
    };
  }, [source, compact, locale]);
  return error ? (
    <Failure message={error} />
  ) : (
    <article
      className="empty:min-h-36"
      ref={host}
      inert={busy}
      data-compact={compact || undefined}
      aria-current={selected || undefined}
    />
  );
}
